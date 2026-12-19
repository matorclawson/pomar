use std::io;
/// Routing fence, used only on an already authorized local channel.
pub struct Seat {
    session: String,
    header: Vec<u8>,
}
impl Seat {
    pub fn new(env: &str, session: &str, incarnation: &str) -> io::Result<Self> {
        for id in [env, session, incarnation] {
            if id.is_empty()
                || id.len() > 128
                || !id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            {
                return Err(io::Error::other("invalid seat identity"));
            }
        }
        Ok(Self {
            session: session.into(),
            header: format!("POMAR_SEAT_V1 {env} {session} {incarnation}\n").into_bytes(),
        })
    }
    pub fn session(&self) -> &str {
        &self.session
    }
    pub fn preface(&self) -> &[u8] {
        &self.header
    }
}
