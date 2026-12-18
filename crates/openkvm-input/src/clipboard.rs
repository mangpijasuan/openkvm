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
        self.last_text = Some(text.to_owned());
        #[cfg(feature = "desktop-hooks")]
        if let Some(cb) = &mut self.inner {
            let _ = cb.set_text(text.to_owned());
        }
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
