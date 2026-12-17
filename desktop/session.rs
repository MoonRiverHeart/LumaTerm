use crate::{
    config::{Auth, Profile, Protocol, home},
    telnet::{self, Telnet},
};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD_NO_PAD};
use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use sha2::{Digest, Sha256};
use ssh2::Session;
use std::{
    io::{ErrorKind, Read, Write},
    net::{TcpStream, ToSocketAddrs},
    path::PathBuf,
    sync::mpsc::{self, Receiver, SyncSender, TryRecvError},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

pub type Size = (u16, u16);
pub type Secret = Zeroizing<String>;
pub enum Input {
    Data(Vec<u8>),
    Resize(Size),
    Trust,
    Files(crate::files::Request),
}
pub enum Event {
    Verify(String),
    // Only successful SSH logins can supply an in-memory retry credential.
    Ready(Option<(String, Secret)>),
    NeedSecret(String),
    Output(Vec<u8>),
    Notice(String),
    File(crate::files::Reply),
    Closed(String),
}

pub struct Link {
    pub tx: SyncSender<Input>,
    pub rx: Receiver<Event>,
    closed: Arc<AtomicBool>,
    notifier: Arc<Notifier>,
}
struct Notifier {
    pending: AtomicBool,
    wake: Option<winit::event_loop::EventLoopProxy<()>>,
}
impl Notifier {
    fn schedule(&self) {
        if let Some(w) = &self.wake
            && !self.pending.swap(true, Ordering::AcqRel)
        {
            let _ = w.send_event(());
        }
    }
}
pub const CAPACITY: usize = 32;
impl Link {
    // Re-arm before draining. Any send after this point schedules another
    // wake, even when it arrives between the final read and the next sleep.
    pub fn arm(&self) {
        self.notifier.pending.store(false, Ordering::Release);
    }
    pub fn schedule(&self) {
        self.notifier.schedule();
    }
}
impl Drop for Link {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Release);
    }
}
#[derive(Clone)]
pub struct Sink {
    tx: SyncSender<Event>,
    closed: Arc<AtomicBool>,
    notifier: Arc<Notifier>,
}
impl Sink {
    pub fn closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }
    pub fn send(&self, event: Event) -> Result<()> {
        self.tx
            .send(event)
            .map_err(|_| anyhow::anyhow!("会话已关闭"))?;
        self.notifier.schedule();
        Ok(())
    }
}
pub fn start(
    profile: Profile,
    secret: Secret,
    known: Option<String>,
    size: Size,
    wake: Option<winit::event_loop::EventLoopProxy<()>>,
) -> Link {
    let (tx, commands) = mpsc::sync_channel(256);
    let (output, rx) = mpsc::sync_channel(CAPACITY);
    let notifier = Arc::new(Notifier {
        pending: AtomicBool::new(false),
        wake,
    });
    let closed = Arc::new(AtomicBool::new(false));
    let sink = Sink {
        tx: output,
        closed: closed.clone(),
        notifier: notifier.clone(),
    };
    thread::spawn(move || {
        let result = match profile.protocol {
            Protocol::Local => local(size, &commands, &sink),
            Protocol::Telnet => telnet(&profile, size, &commands, &sink),
            Protocol::Ssh => ssh(profile, secret, known, size, &commands, &sink),
        };
        let _ = sink.send(Event::Closed(match result {
            Ok(()) => "已断开".into(),
            Err(e) => format!("{e:#}"),
        }));
    });
    Link {
        tx,
        rx,
        closed,
        notifier,
    }
}

fn pty((cols, rows): Size) -> PtySize {
    PtySize {
        cols,
        rows,
        pixel_width: 0,
        pixel_height: 0,
    }
}
fn local(size: Size, rx: &Receiver<Input>, sink: &Sink) -> Result<()> {
    let pair = native_pty_system().openpty(pty(size))?;
    // The CI environment sets /bin/sh globally. Exercise native PowerShell
    // on Windows without loading a user's interactive profile.
    let shell = if cfg!(all(test, windows)) {
        None
    } else {
        std::env::var_os("LUMATERM_SHELL")
    };
    let mut cmd = if let Some(shell) = shell {
        CommandBuilder::new(shell)
    } else {
        #[cfg(windows)]
        {
            let pwsh = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
                .any(|d| d.join("pwsh.exe").is_file());
            let mut c = CommandBuilder::new(if pwsh { "pwsh.exe" } else { "powershell.exe" });
            c.arg("-NoLogo");
            #[cfg(test)]
            c.arg("-NoProfile");
            c
        }
        #[cfg(not(windows))]
        {
            CommandBuilder::new(std::env::var_os("SHELL").unwrap_or_else(|| "/bin/sh".into()))
        }
    };
    cmd.env("TERM", "xterm-256color");
    cmd.env("COLORTERM", "truecolor");
    cmd.cwd(home());
    let mut reader = pair.master.try_clone_reader()?;
    let mut writer = pair.master.take_writer()?;
    let mut child = pair.slave.spawn_command(cmd).context("无法启动 Shell")?;
    drop(pair.slave);
    let out = sink.clone();
    let result = (|| -> Result<()> {
        sink.send(Event::Ready(None))?;
        let reader = thread::spawn(move || {
            let mut buf = [0; 8192];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => return,
                    Ok(n) => {
                        if out.send(Event::Output(buf[..n].to_vec())).is_err() {
                            return;
                        }
                    }
                    Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                    Err(_) => return,
                }
            }
        });
        while !reader.is_finished() {
            match rx.recv_timeout(Duration::from_millis(60)) {
                Ok(Input::Data(bytes)) => {
                    writer.write_all(&bytes)?;
                    writer.flush()?;
                }
                Ok(Input::Resize(s)) => pair.master.resize(pty(s))?,
                Ok(_) => {}
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(_) => break,
            }
        }
        Ok(())
    })();
    drop(writer);
    drop(pair.master);
    let _ = child.kill();
    let _ = child.wait();
    result
}

fn connect(profile: &Profile) -> Result<TcpStream> {
    let mut last = None;
    for addr in (profile.host.as_str(), profile.port)
        .to_socket_addrs()
        .context("主机地址解析失败")?
    {
        match TcpStream::connect_timeout(&addr, Duration::from_secs(10)) {
            Ok(stream) => {
                stream.set_nodelay(true)?;
                stream.set_read_timeout(Some(Duration::from_secs(15)))?;
                stream.set_write_timeout(Some(Duration::from_secs(15)))?;
                return Ok(stream);
            }
            Err(e) => last = Some(e),
        }
    }
    Err(last.context("主机没有可用地址")?).context("连接失败")
}

fn telnet(p: &Profile, mut size: Size, rx: &Receiver<Input>, sink: &Sink) -> Result<()> {
    let mut stream = connect(p)?;
    stream.set_read_timeout(Some(Duration::from_millis(16)))?;
    let mut state = Telnet::default();
    let mut buf = [0; 8192];
    let mut banner = Some(vec![]);
    sink.send(Event::Ready(None))?;
    loop {
        for _ in 0..64 {
            match rx.try_recv() {
                Ok(Input::Data(bytes)) => stream.write_all(&telnet::encode(&bytes))?,
                Ok(Input::Resize(s)) => {
                    size = s;
                    stream.write_all(&state.resize(s))?;
                }
                Ok(_) => {}
                Err(TryRecvError::Empty) => break,
                Err(_) => return Ok(()),
            }
        }
        match stream.read(&mut buf) {
            Ok(0) => return Ok(()),
            Ok(n) => {
                let (mut text, reply) = state.parse(&buf[..n], size);
                stream.write_all(&reply)?;
                if let Some(mut start) = banner.take() {
                    start.append(&mut text);
                    ensure!(
                        !start.starts_with(b"SSH-"),
                        "此端口提供 SSH 服务，请切换协议"
                    );
                    if b"SSH-".starts_with(&start) {
                        banner = Some(start);
                        continue;
                    }
                    text = start;
                }
                if !text.is_empty() {
                    sink.send(Event::Output(text))?;
                }
            }
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::TimedOut | ErrorKind::WouldBlock | ErrorKind::Interrupted
                ) =>
            {
                continue;
            }
            Err(e) => return Err(e.into()),
        }
    }
}

fn handshake(p: &Profile) -> Result<(Session, String)> {
    let mut s = Session::new()?;
    s.set_tcp_stream(connect(p)?);
    s.set_timeout(15_000);
    s.handshake().context("SSH 握手失败")?;
    let key = s.host_key().context("服务器没有主机密钥")?.0;
    let fingerprint = format!("SHA256:{}", STANDARD_NO_PAD.encode(Sha256::digest(key)));
    Ok((s, fingerprint))
}
fn authenticate(s: &Session, p: &Profile, secret: &str) -> Result<()> {
    match p.auth {
        Auth::Password => s.userauth_password(&p.username, secret),
        Auth::Agent => s.userauth_agent(&p.username),
        Auth::Key => {
            let key = p
                .key_path
                .strip_prefix("~/")
                .map(|rest| home().join(rest))
                .unwrap_or_else(|| PathBuf::from(&p.key_path));
            s.userauth_pubkey_file(
                &p.username,
                None,
                &key,
                (!secret.is_empty()).then_some(secret),
            )
        }
    }
    .context("SSH 认证失败")?;
    ensure!(s.authenticated(), "SSH 认证未完成");
    s.set_keepalive(true, 30);
    Ok(())
}
pub fn file_session(p: &Profile, secret: &str, fingerprint: &str) -> Result<Session> {
    let (s, actual) = handshake(p)?;
    ensure!(fingerprint == actual, "文件连接的主机密钥不匹配");
    authenticate(&s, p, secret)?;
    Ok(s)
}

fn ssh(
    p: Profile,
    mut secret: Secret,
    known: Option<String>,
    size: Size,
    rx: &Receiver<Input>,
    sink: &Sink,
) -> Result<()> {
    let (s, fp) = handshake(&p)?;
    match known {
        Some(saved) if saved != fp => bail!("主机密钥已变化，已停止连接。当前 {fp}"),
        None => {
            sink.send(Event::Verify(fp.clone()))?;
            ensure!(
                matches!(rx.recv_timeout(Duration::from_secs(120)), Ok(Input::Trust)),
                "主机密钥未确认"
            );
        }
        _ => {}
    }
    let saved = p.remember && secret.is_empty();
    if saved {
        match p.keyring().and_then(|entry| entry.get_password()) {
            Ok(password) => secret = Secret::new(password),
            Err(_) => return sink.send(Event::NeedSecret("无法读取系统密码".into())),
        }
    }
    if sink.closed() {
        return Ok(());
    }
    // Transient failures on startup must not erase a saved credential.
    if let Err(err) = authenticate(&s, &p, &secret) {
        if p.auth == Auth::Agent {
            return Err(err);
        }
        return sink.send(Event::NeedSecret(format!("{err:#}")));
    }
    let mut keep_in_memory = !p.remember;
    if p.remember
        && !saved
        && let Err(e) = p.keyring().and_then(|entry| entry.set_password(&secret))
    {
        keep_in_memory = true;
        sink.send(Event::Notice(format!("连接成功，系统未保存密码 · {e}")))?;
    }
    let mut ch = s.channel_session()?;
    // RFC 8160 IUTF8 lets the remote line discipline erase whole characters.
    // Only request LC_CTYPE for this channel. Servers can refuse environment
    // requests and still provide a usable shell.
    let utf8 = !p.gbk;
    let mut modes = ssh2::PtyModes::new();
    modes.set_boolean(42u8, utf8);
    if utf8 {
        let _ = ch.setenv("LC_CTYPE", "C.UTF-8");
    }
    ch.request_pty(
        "xterm-256color",
        Some(modes),
        Some((size.0.into(), size.1.into(), 0, 0)),
    )?;
    ch.shell()?;
    s.set_blocking(false);
    let mut files = None;
    let retry = (keep_in_memory && !secret.is_empty() && p.auth != Auth::Agent)
        .then(|| (fp.clone(), secret.clone()));
    sink.send(Event::Ready(retry))?;
    let mut buf = [0; 16384];
    let mut write = None;
    let mut resize = None;
    let mut keep = Instant::now();
    while !sink.closed() {
        if write.is_none() && resize.is_none() {
            match rx.try_recv() {
                Ok(Input::Data(data)) => write = Some((data, 0)),
                Ok(Input::Resize(size)) => resize = Some(size),
                Ok(Input::Files(req)) => {
                    let queue = files.get_or_insert_with(|| {
                        crate::files::worker(p.clone(), secret.clone(), fp.clone(), sink.clone())
                    });
                    if queue.try_send(req).is_err() {
                        sink.send(Event::File(crate::files::Reply::Error(
                            "传输队列已满".into(),
                        )))?;
                    }
                }
                Err(TryRecvError::Disconnected) => break,
                _ => {}
            }
        }
        let mut idle = true;
        if let Some((ref bytes, ref mut i)) = write {
            match ch.write(&bytes[*i..]) {
                Ok(0) => bail!("SSH 通道已关闭"),
                Ok(n) => {
                    *i += n;
                    if *i == bytes.len() {
                        write = None;
                    }
                    idle = false;
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => {}
                Err(e) => return Err(e.into()),
            }
        }
        if let Some((cols, rows)) = resize {
            match ch.request_pty_size(cols.into(), rows.into(), None, None) {
                Ok(()) => resize = None,
                Err(e) if e.code() == ssh2::ErrorCode::Session(-37) => {}
                Err(e) => return Err(e.into()),
            }
        }
        match ch.read(&mut buf) {
            Ok(0) if ch.eof() => break,
            Ok(0) => {}
            Ok(n) => {
                sink.send(Event::Output(buf[..n].to_vec()))?;
                idle = false;
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => {}
            Err(e) => return Err(e.into()),
        }
        if keep.elapsed().as_secs() >= 30 {
            s.keepalive_send()?;
            keep = Instant::now();
        }
        if idle {
            thread::sleep(Duration::from_millis(8));
        }
    }
    let _ = ch.close();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    fn next(link: &Link) -> Event {
        link.rx.recv_timeout(Duration::from_secs(10)).unwrap()
    }
    fn ready(link: &Link) {
        match next(link) {
            Event::Ready(_) => {}
            Event::Closed(msg) => panic!("{msg}"),
            _ => panic!("not ready"),
        }
    }
    fn wait_for(link: &Link, text: &str) {
        let mut received = vec![];
        while let Event::Output(data) = next(link) {
            received.extend(data);
            if String::from_utf8_lossy(&received).contains(text) {
                return;
            }
        }
        panic!("missing output {text}");
    }
    #[test]
    fn loopback_telnet() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let p = Profile {
            protocol: Protocol::Telnet,
            host: "127.0.0.1".into(),
            port: listener.local_addr().unwrap().port(),
            ..Profile::default()
        };
        let server = thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            s.set_read_timeout(Some(Duration::from_secs(4))).unwrap();
            s.write_all(&[255, 251, 1]).unwrap();
            s.write_all(b"login: ").unwrap();
            let mut reply = [0; 9];
            s.read_exact(&mut reply).unwrap();
            assert_eq!(&reply, b"\xff\xfd\x01demo\r\n");
            s.write_all(b"welcome\r\n").unwrap();
        });
        let l = start(p, Secret::default(), None, (80, 24), None);
        ready(&l);
        wait_for(&l, "login:");
        l.tx.send(Input::Data(b"demo\r".to_vec())).unwrap();
        wait_for(&l, "welcome");
        assert!(matches!(next(&l), Event::Closed(_)));
        server.join().unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn local_pty_retains_state_and_resizes() {
        let l = start(Profile::local(), Secret::default(), None, (91, 30), None);
        ready(&l);
        l.tx.send(Input::Resize((88, 22))).unwrap();
        l.tx.send(Input::Data(b"cd / && v=hello\r".to_vec()))
            .unwrap();
        l.tx.send(Input::Data(
            b"printf 'PTY-%s-%s-' \"$v\" \"$PWD\"; stty size\r".to_vec(),
        ))
        .unwrap();
        wait_for(&l, "PTY-hello-/-22 88");
        l.tx.send(Input::Data(b"exit\r".to_vec())).unwrap();
        while let Event::Output(_) = next(&l) {}
    }
    #[test]
    #[ignore = "requires a disposable loopback SSH server"]
    fn loopback_ssh() {
        let p = Profile {
            protocol: Protocol::Ssh,
            host: "127.0.0.1".into(),
            port: std::env::var("TEST_PORT").unwrap().parse().unwrap(),
            username: std::env::var("TEST_USER").unwrap(),
            auth: Auth::Key,
            key_path: std::env::var("TEST_KEY").unwrap(),
            ..Profile::default()
        };
        let l = start(
            p.clone(),
            Secret::default(),
            Some("wrong".into()),
            (80, 24),
            None,
        );
        assert!(matches!(next(&l),Event::Closed(msg) if msg.contains("密钥已变化")));
        let l = start(p.clone(), Secret::default(), None, (80, 24), None);
        match next(&l) {
            Event::Verify(fp) => assert!(fp.starts_with("SHA256:")),
            Event::Closed(msg) => panic!("{msg}"),
            _ => panic!("missing fingerprint"),
        }
        l.tx.send(Input::Trust).unwrap();
        ready(&l);
        l.tx.send(Input::Data(b"printf 'SSH-%s' ok\r".to_vec()))
            .unwrap();
        wait_for(&l, "SSH-ok");
        let temp = tempfile::tempdir().unwrap();
        if std::env::var_os("TEST_UTF8_LOCALE").is_some() {
            // The fixture starts with a C locale and accepts LC_CTYPE only.
            // Use real ls quoting, without echoing the name in the command.
            std::fs::write(temp.path().join("考试"), "").unwrap();
            let path = temp.path().to_string_lossy().replace('\'', "'\\''");
            let cmd = format!(
                "printf charset=; locale charmap; command ls -1 --quoting-style=shell-escape '{path}'\r"
            );
            l.tx.send(Input::Data(cmd.into_bytes())).unwrap();
            let mut tab = crate::terminal::Tab::new(p);
            loop {
                let Event::Output(bytes) = next(&l) else {
                    panic!("SSH ended prematurely")
                };
                tab.feed(&bytes);
                if tab.log.rows.iter().any(|row| row.text == "考试") {
                    break;
                }
                assert!(!tab.parser.screen().contents().contains(r"\350\200\203"));
            }
            assert!(tab.log.rows.iter().any(|row| row.text == "charset=UTF-8"));
            assert!(tab.parser.screen().contents().contains("考试"));
        }
        let remote = temp.path().join("remote");
        let local = temp.path().join("local");
        std::fs::create_dir(&local).unwrap();
        std::fs::create_dir(&remote).unwrap();
        let file = temp.path().join("test.txt");
        std::fs::write(&file, "中文 round trip").unwrap();
        for (upload, from, to) in [
            (true, file, remote.clone()),
            (false, remote.join("test.txt"), local.clone()),
        ] {
            l.tx.send(Input::Files(crate::files::Request::Copy {
                upload,
                from,
                to,
            }))
            .unwrap();
            loop {
                match next(&l) {
                    Event::File(crate::files::Reply::Done(..)) => break,
                    Event::File(crate::files::Reply::Error(e)) | Event::Closed(e) => panic!("{e}"),
                    _ => {}
                }
            }
        }
        assert_eq!(
            std::fs::read_to_string(local.join("test.txt")).unwrap(),
            "中文 round trip"
        );
    }
}
