use zed_extension_api as zed;

struct HidExtension;

impl zed::Extension for HidExtension {
  fn new() -> Self {
    Self
  }

  fn language_server_command(
    &mut self,
    _language_server_id: &zed::LanguageServerId,
    worktree: &zed::Worktree,
  ) -> zed::Result<zed::Command> {
    let command = worktree
      .which("hid-lsp")
      .ok_or_else(|| "could not find `hid-lsp`, add it to path or set `lsp.hid-lsp.binary.path`".to_owned())?;

    Ok(zed::Command {
      command,
      args: Vec::new(),
      env: Vec::new(),
    })
  }
}

zed::register_extension!(HidExtension);
