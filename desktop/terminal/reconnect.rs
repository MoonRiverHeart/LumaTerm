//! A reconnect replaces only the selected terminal's transport. Leave the
//! previous screen and the shared journal intact until a new shell is ready.
use super::*;
use crate::config::Auth;

impl Terminal {
    pub fn clear_credentials(&mut self) {
        self.retry = None;
        self.retry_input = None;
    }

    fn retry_secret(&mut self, known: Option<&str>) -> Option<Secret> {
        if self.profile.protocol != Protocol::Ssh || self.profile.auth == Auth::Agent {
            return Some(Secret::default());
        }
        if let Some(input) = self.retry_input.take() {
            if !input.is_empty() || self.profile.auth == Auth::Key {
                return Some(input);
            }
            self.retry_input = Some(input);
            return None;
        } else if let Some((fingerprint, secret)) = &self.retry
            && Some(fingerprint.as_str()) == known
        {
            return Some(secret.clone());
        }
        self.retry = None;
        if self.profile.auth == Auth::Key || self.profile.remember {
            // Try the key without a passphrase or let the worker read the keyring.
            return Some(Secret::default());
        }
        self.retry_input = Some(Secret::default());
        None
    }

    pub fn reconnect(&mut self, known: Option<String>, wake: Option<EventLoopProxy<()>>) {
        if !matches!(self.status, Status::Closed(_)) {
            return;
        }
        let Some(secret) = self.retry_secret(known.as_deref()) else {
            return;
        };
        self.status = Status::Connecting;
        self.reconnecting = true;
        self.start(secret, known, wake);
    }

    pub fn cancel_reconnect(&mut self) {
        self.link = None;
        self.reconnecting = false;
        self.status = Status::Closed("已取消重新连接".into());
    }

    pub(super) fn begin_reconnected_shell(&mut self, log: &mut Journal) {
        log.begin_shell(self.lane);
        self.running = None;
        self.suggest = None;
        self.locale_hint = false;
        self.selection = None;
        self.direct = prompt::Direct::default();
        self.blanks = 0..0;
        self.line_start = 0;
        self.decoder = self
            .profile
            .gbk
            .then(|| encoding_rs::GBK.new_decoder_without_bom_handling());
        let screen = self.rendered_screen();
        let history = self.parser.screen().scrollback_capacity().max(1000);
        self.parser = vt100::Parser::new_with_callbacks(
            nz(self.size.1),
            nz(self.size.0),
            history,
            ShellEvents::default(),
        );
        self.restore_screen(self.size, 0, &screen, true);
        if self.files.started {
            self.files.pending = 0;
            self.files.status.clear();
            for i in 0..2 {
                let path = self.files.panes[i].path.clone();
                let _ = self.request(Request::List(i == 1, path));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        app::{App, Confirm, Page},
        config::Config,
    };
    use std::{thread, time::Duration};

    fn closed(profile: Profile) -> App {
        let mut app = App::new(
            Config {
                connections: vec![profile.clone()],
                ..Config::default()
            },
            None,
            None,
        );
        let mut tab = Tab::new(profile.clone());
        tab.status = Status::Closed("offline".into());
        tab.title = "node · 2".into();
        tab.others.push(Terminal::new(profile, 2, false));
        tab.next_lane = 3;
        tab.draft = "keep draft".into();
        tab.log.command("previous");
        tab.feed(b"previous\r\nexisting log\r\n");
        tab.log.query = "existing".into();
        tab.log.read.top = Some(1);
        app.tabs.push(tab);
        app.page(Page::Session);
        app
    }

    fn wait(app: &mut App, condition: impl Fn(&Tab) -> bool) {
        let start = Instant::now();
        while !condition(&app.tabs[0]) {
            app.poll();
            if start.elapsed() > Duration::from_secs(10) {
                if let Status::Closed(msg) = &app.tabs[0].status {
                    panic!("unexpected disconnection: {msg}")
                }
                panic!("timed out while waiting for terminal");
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn check_tab(app: &App) {
        assert!(app.page == Page::Session && !app.overlay());
        assert_eq!((app.active, app.tabs.len()), (0, 1));
        let tab = &app.tabs[0];
        assert_eq!(tab.title, "node · 2");
        assert_eq!(
            (
                tab.lane,
                tab.others.len(),
                tab.others[0].lane,
                tab.next_lane
            ),
            (1, 1, 2, 3)
        );
        assert_eq!(tab.draft, "keep draft");
        assert_eq!(tab.log.query, "existing");
        assert_eq!(tab.log.read.top, Some(1));
        assert_eq!(tab.log.rows[1].text, "existing log");
    }

    #[test]
    fn passwords_are_lane_local_and_bound_to_the_verified_host() {
        let mut app = closed(Profile::default());
        app.tabs[0].retry = Some(("trusted".into(), Secret::new("ephemeral".into())));
        assert_eq!(
            app.tabs[0].retry_secret(Some("trusted")).unwrap().as_str(),
            "ephemeral"
        );
        assert!(
            app.tabs[0].others[0]
                .retry_secret(Some("trusted"))
                .is_none()
        );
        assert!(app.tabs[0].retry_secret(Some("changed")).is_none());
        assert!(app.tabs[0].retry.is_none());
        app.tabs[0].retry = Some(("trusted".into(), Secret::new("ephemeral".into())));
        app.confirm(Confirm::Forget).unwrap();
        assert!(app.tabs[0].retry.is_none() && app.tabs[0].others[0].retry_input.is_none());
        for auth in [Auth::Agent, Auth::Key, Auth::Password] {
            let mut t = Terminal::new(
                Profile {
                    auth,
                    remember: auth == Auth::Password,
                    ..Profile::default()
                },
                1,
                false,
            );
            assert!(t.retry_secret(Some("trusted")).unwrap().is_empty());
            assert!(t.retry_input.is_none());
        }
    }

    #[test]
    fn missing_password_stays_in_session_and_never_enters_a_draft_or_snapshot() {
        use luma_ui::{Context, Event as UiEvent, Pixmap};
        let dir = tempfile::tempdir().unwrap();
        let mut app = closed(Profile::default());
        app.path = Some(dir.path().join("workspace.json"));
        let mut ui = Context::default();
        let mut image = Pixmap::new(1180, 768).unwrap();
        ui.render(&mut image, 1., |ui| app.view(ui));
        for event in [UiEvent::Move(1110., 74.), UiEvent::Down, UiEvent::Up] {
            ui.event(event);
        }
        for _ in 0..2 {
            ui.render(&mut image, 1., |ui| app.view(ui));
        }
        check_tab(&app);
        assert_eq!(app.editor.focus, "retry_secret");
        app.key("not-in-snapshot").unwrap();
        assert_eq!(
            app.tabs[0].retry_input.as_deref().unwrap(),
            "not-in-snapshot"
        );
        app.save_workspace().unwrap();
        let checkpoint = std::fs::read_to_string(dir.path().join("last-session.json")).unwrap();
        assert!(!checkpoint.contains("not-in-snapshot"));
        assert!(
            !serde_json::to_string(&app.config)
                .unwrap()
                .contains("not-in-snapshot")
        );
        assert!(app.config.history.is_empty());
        app.key("\x1b").unwrap();
        assert!(app.tabs[0].retry_input.is_none());
        check_tab(&app);
    }

    #[test]
    fn telnet_reconnect_preserves_history_lane_and_current_view() {
        use std::{io::Write, net::TcpListener};
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut app = closed(Profile {
            protocol: Protocol::Telnet,
            host: "127.0.0.1".into(),
            port: server.local_addr().unwrap().port(),
            ..Default::default()
        });
        app.tabs[0].mode = Mode::Logs;
        let listener = thread::spawn(move || {
            let (mut connection, _) = server.accept().unwrap();
            connection.write_all(b"reconnected\r\n").unwrap();
        });
        app.reconnect();
        app.reconnect();
        assert!(app.tabs[0].status == Status::Connecting);
        wait(&mut app, |t| matches!(t.status, Status::Closed(_)));
        listener.join().unwrap();
        check_tab(&app);
        let t = &app.tabs[0];
        assert!(t.mode == Mode::Logs);
        assert_eq!(t.log.rows.back().unwrap().text, "reconnected");
        assert!(t.parser.screen().contents().contains("existing log"));
        assert_ne!(t.log.rows[1].unit, t.log.rows.back().unwrap().unit);
    }

    #[test]
    #[ignore = "requires a disposable OpenSSH server with an encrypted key"]
    fn reconnect_with_encrypted_key() {
        let p = Profile {
            protocol: Protocol::Ssh,
            host: "127.0.0.1".into(),
            port: std::env::var("TEST_PORT").unwrap().parse().unwrap(),
            username: std::env::var("TEST_USER").unwrap(),
            auth: Auth::Key,
            key_path: std::env::var("TEST_KEY").unwrap(),
            ..Default::default()
        };
        let mut app = closed(p.clone());
        app.reconnect();
        wait(&mut app, |t| matches!(t.status, Status::Verify(_)));
        app.tabs[0].cancel_reconnect();
        check_tab(&app);
        app.reconnect();
        wait(&mut app, |t| matches!(t.status, Status::Verify(_)));
        let Status::Verify(fp) = &app.tabs[0].status else {
            unreachable!()
        };
        app.config.fingerprints.insert(p.endpoint(), fp.clone());
        app.tabs[0].send(Input::Trust).unwrap();
        wait(&mut app, |t| t.retry_input.is_some());
        check_tab(&app);
        assert_eq!(app.editor.focus, "retry_secret");
        app.key(&std::env::var("TEST_KEY_PASSPHRASE").unwrap())
            .unwrap();
        app.key("\r").unwrap();
        wait(&mut app, |t| t.status == Status::Live);
        assert!(app.tabs[0].retry.is_some());
        app.tabs[0].write(b"exit\r".to_vec()).unwrap();
        wait(&mut app, |t| matches!(t.status, Status::Closed(_)));
        app.reconnect();
        assert!(app.tabs[0].retry_input.is_none());
        wait(&mut app, |t| t.status == Status::Live);
        check_tab(&app);
        app.tabs[0]
            .write(b"printf 'RETRY-%s\\n' OK\r".to_vec())
            .unwrap();
        wait(&mut app, |t| {
            t.log.rows.iter().any(|s| s.text.contains("RETRY-OK"))
        });
    }
}
