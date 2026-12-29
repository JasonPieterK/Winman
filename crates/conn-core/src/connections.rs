//! Open network connections and who owns them.

use std::net::SocketAddr;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Listening,
    Connected,
    Opening,
    Closing,
    /// UDP has no states.
    None,
}

impl State {
    /// From the numbers Windows uses for TCP.
    pub fn from_tcp(code: u32) -> Self {
        match code {
            2 => State::Listening,
            5 => State::Connected,
            3 | 4 => State::Opening,
            _ => State::Closing,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            State::Listening => "Listening",
            State::Connected => "Connected",
            State::Opening => "Opening",
            State::Closing => "Closing",
            State::None => "",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Connection {
    pub tcp: bool,
    pub local: SocketAddr,
    /// `None` for listeners and UDP.
    pub remote: Option<SocketAddr>,
    pub state: State,
    pub pid: u32,
}

impl Connection {
    pub fn protocol(&self) -> &'static str {
        match (self.tcp, self.local.is_ipv4()) {
            (true, true) => "TCP",
            (true, false) => "TCP6",
            (false, true) => "UDP",
            (false, false) => "UDP6",
        }
    }

    /// Windows can only cut a connected IPv4 TCP connection.
    pub fn can_close(&self) -> bool {
        self.tcp && self.local.is_ipv4() && self.remote.is_some() && self.state == State::Connected
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_connected_ipv4_tcp_can_be_closed() {
        let mut c = Connection {
            tcp: true,
            local: "10.0.0.2:5000".parse().unwrap(),
            remote: Some("1.1.1.1:443".parse().unwrap()),
            state: State::from_tcp(5),
            pid: 1,
        };
        assert!(c.can_close());
        c.tcp = false;
        assert!(!c.can_close());
    }
}
