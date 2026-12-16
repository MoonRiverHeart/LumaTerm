// Telnet commands can be fragmented anywhere, including inside a doubled IAC.
// Do not buffer untrusted subnegotiations past the two TTYPE bytes we use.
const IAC: u8 = 255;
const DO: u8 = 253;
const DONT: u8 = 254;
const WILL: u8 = 251;
const WONT: u8 = 252;
const SB: u8 = 250;
const SE: u8 = 240;
const TTYPE: u8 = 24;
const NAWS: u8 = 31;
const ECHO: u8 = 1;
const SGA: u8 = 3;

#[derive(Default)]
enum State {
    #[default]
    Data,
    Command,
    Option(u8),
    Sub,
    SubCommand,
}

#[derive(Default)]
pub struct Telnet {
    state: State,
    sub: Vec<u8>,
    remote: [bool; 4],
    local: [bool; 32],
    cr: bool,
}

fn escape(bytes: &[u8], out: &mut Vec<u8>) {
    for &b in bytes {
        out.push(b);
        if b == IAC {
            out.push(b);
        }
    }
}
pub fn encode(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut iter = bytes.iter().copied().peekable();
    while let Some(b) = iter.next() {
        escape(&[b], &mut out);
        if b == b'\r' && iter.peek() != Some(&b'\n') {
            out.push(b'\n');
        }
    }
    out
}
impl Telnet {
    pub fn resize(&self, (w, h): (u16, u16)) -> Vec<u8> {
        if !self.local[NAWS as usize] {
            return vec![];
        }
        let mut out = vec![IAC, SB, NAWS];
        escape(&w.to_be_bytes(), &mut out);
        escape(&h.to_be_bytes(), &mut out);
        out.extend([IAC, SE]);
        out
    }
    fn option(&mut self, cmd: u8, n: u8, size: (u16, u16), out: &mut Vec<u8>) {
        let i = n as usize;
        match cmd {
            WILL if matches!(n, ECHO | SGA) => {
                if !self.remote[i] {
                    out.extend([IAC, DO, n]);
                    self.remote[i] = true;
                }
            }
            WILL => out.extend([IAC, DONT, n]),
            WONT if i < 4 => self.remote[i] = false,
            DO if matches!(n, TTYPE | NAWS | SGA) => {
                if !self.local[i] {
                    self.local[i] = true;
                    out.extend([IAC, WILL, n]);
                    if n == NAWS {
                        out.extend(self.resize(size));
                    }
                }
            }
            DO => out.extend([IAC, WONT, n]),
            DONT if i < 32 && self.local[i] => {
                self.local[i] = false;
                out.extend([IAC, WONT, n]);
            }
            _ => {}
        }
    }
    pub fn parse(&mut self, buf: &[u8], size: (u16, u16)) -> (Vec<u8>, Vec<u8>) {
        use State::*;
        let (mut data, mut reply) = (Vec::with_capacity(buf.len()), Vec::new());
        for &b in buf {
            self.state = match self.state {
                Data if b == IAC => Command,
                Data => {
                    if !(self.cr && b == 0) {
                        data.push(b);
                    }
                    self.cr = b == b'\r';
                    Data
                }
                Command => match b {
                    IAC => {
                        data.push(IAC);
                        Data
                    }
                    DO | DONT | WILL | WONT => Option(b),
                    SB => {
                        self.sub.clear();
                        Sub
                    }
                    _ => Data,
                },
                Option(cmd) => {
                    self.option(cmd, b, size, &mut reply);
                    Data
                }
                Sub if b == IAC => SubCommand,
                Sub => {
                    if self.sub.len() < 3 {
                        self.sub.push(b);
                    }
                    Sub
                }
                SubCommand if b == SE => {
                    if self.sub == [TTYPE, 1] && self.local[TTYPE as usize] {
                        reply.extend([IAC, SB, TTYPE, 0]);
                        reply.extend(b"xterm-256color");
                        reply.extend([IAC, SE]);
                    }
                    Data
                }
                SubCommand => Sub,
            }
        }
        (data, reply)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fragmented_negotiation() {
        let mut t = Telnet::default();
        let bytes = [
            IAC, DO, TTYPE, IAC, SB, TTYPE, 1, IAC, SE, IAC, DO, NAWS, IAC, WILL, ECHO, IAC, WILL,
            ECHO, IAC, WILL, 50, b'A', IAC, IAC, b'\r', 0,
        ];
        let (mut data, mut out) = (vec![], vec![]);
        for b in bytes {
            let (a, c) = t.parse(&[b], (255, 24));
            data.extend(a);
            out.extend(c);
        }
        assert_eq!(data, [65, 255, 13]);
        assert!(
            out.windows(b"xterm-256color".len())
                .any(|s| s == b"xterm-256color")
        );
        assert!(out.ends_with(&[IAC, DO, ECHO, IAC, DONT, 50]));
        assert_eq!(
            t.resize((255, 24)),
            [IAC, SB, NAWS, 0, 255, 255, 0, 24, IAC, SE]
        );
        assert_eq!(encode(&[IAC, 13, 10, 13]), [IAC, IAC, 13, 10, 13, 10]);
    }
}
