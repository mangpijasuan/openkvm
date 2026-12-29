use anyhow::Result;

/// Cross-platform UTF-8 clipboard helper.
pub struct ClipboardSync {
    #[cfg(feature = "desktop-hooks")]
    inner: Option<arboard::Clipboard>,
    last_text: Option<String>,
}

impl ClipboardSync {
    pub fn new() -> Self {
        #[cfg(feature = "desktop-hooks")]
        let inner = arboard::Clipboard::new().ok();
        Self {
            #[cfg(feature = "desktop-hooks")]
            inner,
            last_text: None,
        }
    }

    /// Sets the local OS clipboard text (ignoring duplicates to prevent sync loops).
    pub fn set_text(&mut self, text: &str) -> Result<()> {
        if self.last_text.as_deref() == Some(text) {
            return Ok(());
        }
        #[cfg(feature = "desktop-hooks")]
        if let Some(cb) = &mut self.inner {
            cb.set_text(text.to_owned())
                .map_err(|e| anyhow::anyhow!("failed to set clipboard text: {e}"))?;
        }
        self.last_text = Some(text.to_owned());
        Ok(())
    }

    /// Polls the OS clipboard and returns `Some(new_text)` only when changed externally.
    pub fn poll_change(&mut self) -> Option<String> {
        #[cfg(feature = "desktop-hooks")]
        if let Some(cb) = &mut self.inner {
            if let Ok(current) = cb.get_text() {
                if self.last_text.as_deref() != Some(current.as_str()) {
                    self.last_text = Some(current.clone());
                    return Some(current);
                }
            }
        }
        None
    }
}

impl Default for ClipboardSync {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_text_tracks_last_text_and_ignores_duplicates() {
        let mut cb = ClipboardSync {
            #[cfg(feature = "desktop-hooks")]
            inner: None,
            last_text: None,
        };
        cb.set_text("hello").unwrap();
        assert_eq!(cb.last_text.as_deref(), Some("hello"));
        cb.set_text("hello").unwrap();
        assert_eq!(cb.last_text.as_deref(), Some("hello"));
        cb.set_text("world").unwrap();
        assert_eq!(cb.last_text.as_deref(), Some("world"));
    }
}
