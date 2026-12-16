// SFTP has its own authenticated transport: a slow transfer must not block PTY I/O.
use crate::{
    config::Profile,
    session::{Event, Secret, Sink, file_session},
};
use anyhow::{Context, Result, ensure};
use ssh2::{OpenFlags, OpenType, Sftp};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::mpsc::{self, SyncSender},
    time::Instant,
};

#[derive(Clone)]
pub enum Request {
    List(bool, PathBuf),
    Copy {
        upload: bool,
        from: PathBuf,
        to: PathBuf,
    },
}
pub enum Reply {
    Listing(bool, PathBuf, Vec<Item>),
    Progress(String),
    Done(bool, PathBuf),
    Error(String),
}
pub struct Item {
    pub name: String,
    pub dir: bool,
    pub bytes: u64,
}
#[derive(Default)]
pub struct Pane {
    pub path: PathBuf,
    pub items: Vec<Item>,
    pub scroll: usize,
    pub query: String,
}
#[derive(Default)]
pub struct Browser {
    pub panes: [Pane; 2],
    pub status: String,
    pub started: bool,
    pub pending: usize,
}

pub fn worker(profile: Profile, secret: Secret, key: String, sink: Sink) -> SyncSender<Request> {
    let (tx, rx) = mpsc::sync_channel::<Request>(32);
    std::thread::spawn(move || {
        let mut channel = None;
        for req in rx {
            if sink.closed() {
                break;
            }
            let result = (|| {
                if let Request::List(false, path) = &req {
                    return list(None, path);
                }
                if channel.is_none() {
                    channel = Some(file_session(&profile, &secret, &key)?.sftp()?);
                }
                let sftp = channel.as_ref().unwrap();
                match req {
                    Request::List(_, path) => list(Some(sftp), &path),
                    Request::Copy { upload, from, to } => {
                        let mut last = Instant::now();
                        copy(sftp, upload, &from, &to, |n, total| {
                            ensure!(!sink.closed(), "传输已取消");
                            if last.elapsed().as_millis() > 120 {
                                last = Instant::now();
                                sink.send(Event::File(Reply::Progress(format!(
                                    "{}  ·  {} / {} KiB",
                                    from.display(),
                                    n / 1024,
                                    total / 1024
                                ))))?;
                            }
                            Ok(())
                        })?;
                        Ok(Reply::Done(upload, to))
                    }
                }
            })();
            let reply = result.unwrap_or_else(|e: anyhow::Error| {
                channel = None;
                Reply::Error(format!("{e:#}"))
            });
            if sink.send(Event::File(reply)).is_err() {
                break;
            }
        }
    });
    tx
}

fn list(sftp: Option<&Sftp>, path: &Path) -> Result<Reply> {
    let mut items = Vec::new();
    let path = if let Some(s) = sftp {
        let path = s.realpath(if path == Path::new("~") || path.as_os_str().is_empty() {
            Path::new(".")
        } else {
            path
        })?;
        for (p, stat) in s.readdir(&path)? {
            if let Some(name) = p.file_name().and_then(|s| s.to_str())
                && (stat.is_dir() || stat.is_file())
            {
                items.push(Item {
                    name: name.into(),
                    dir: stat.is_dir(),
                    bytes: stat.size.unwrap_or(0),
                });
            }
        }
        path
    } else {
        for entry in fs::read_dir(path)?.flatten() {
            if let Ok(meta) = entry.metadata()
                && !meta.is_symlink()
                && let Ok(name) = entry.file_name().into_string()
            {
                items.push(Item {
                    name,
                    dir: meta.is_dir(),
                    bytes: meta.len(),
                });
            }
        }
        path.to_owned()
    };
    items.sort_by(|a, b| b.dir.cmp(&a.dir).then_with(|| a.name.cmp(&b.name)));
    Ok(Reply::Listing(sftp.is_some(), path, items))
}

fn copy(
    s: &Sftp,
    upload: bool,
    from: &Path,
    to: &Path,
    mut progress: impl FnMut(u64, u64) -> Result<()>,
) -> Result<()> {
    let name = from.file_name().context("没有文件名")?;
    let dest = to.join(name);
    let pump = |src: &mut dyn Read,
                dst: &mut dyn Write,
                total: u64,
                progress: &mut dyn FnMut(u64, u64) -> Result<()>|
     -> Result<()> {
        let mut buf = [0; 65536];
        let mut n = 0;
        loop {
            let count = src.read(&mut buf)?;
            if count == 0 {
                break;
            }
            dst.write_all(&buf[..count])?;
            n += count as u64;
            progress(n, total)?;
        }
        dst.flush()?;
        ensure!(n == total, "传输期间文件长度有变化");
        Ok(())
    };
    if upload {
        let mut src = fs::File::open(from)?;
        let size = src.metadata()?.len();
        let mut dst = s
            .open_mode(
                &dest,
                OpenFlags::WRITE | OpenFlags::EXCLUSIVE,
                0o600,
                OpenType::File,
            )
            .context("无法新建远程文件，请检查同名文件和权限")?;
        if let Err(e) = pump(&mut src, &mut dst, size, &mut progress).and_then(|_| Ok(dst.close()?))
        {
            drop(dst);
            let _ = s.unlink(&dest);
            return Err(e);
        }
    } else {
        let mut src = s.open(from)?;
        let size = src.stat()?.size.context("未知的文件大小")?;
        let mut dst = tempfile::NamedTempFile::new_in(to)?;
        pump(&mut src, &mut dst, size, &mut progress)?;
        dst.persist_noclobber(dest)
            .context("无法保存，请检查同名文件和权限")?;
    }
    Ok(())
}
