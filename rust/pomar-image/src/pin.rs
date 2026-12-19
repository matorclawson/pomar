//! Requested manifest pin checked before traversal and compared after selection.
pub struct ManifestPin<'a>(&'a str);

impl<'a> ManifestPin<'a> {
    pub fn parse(pin: &'a str) -> Option<Self> {
        let hex = pin.strip_prefix("sha256:")?;
        (hex.len() == 64
            && hex
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
        .then_some(Self(pin))
    }

    pub fn refusal(&self, selected_manifest: &str) -> Option<String> {
        (selected_manifest != self.0).then(|| {
            format!(
                "the linux/arm64 manifest is {selected_manifest}, not the pinned {}",
                self.0
            )
        })
    }
}
