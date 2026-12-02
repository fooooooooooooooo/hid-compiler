use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{Context, Result, ensure};
use hid::generated::HUT_PDF_SHA256;
use sha2::{Digest, Sha256};

use super::read_bounded;

const PDF_URL: &str = "https://www.usb.org/sites/default/files/hut1_7.pdf";
const MAX_PDF: usize = 8 * 1024 * 1024;

const MAX_LAYOUT: usize = 4 * 1024 * 1024;

pub fn layout(path: Option<&Path>) -> Result<String> {
  let pdf = if let Some(path) = path {
    let input = || -> Result<_> {
      ensure!(path.metadata()?.is_file(), "not a regular file");

      read_bounded(File::open(path)?, MAX_PDF)
    };

    input().with_context(|| format!("read `{}`", path.display()))?
  } else {
    let mut curl = Command::new("curl");

    curl.args([
      "--disable",
      "--fail",
      "--silent",
      "--show-error",
      "--proto",
      "=https",
      "--connect-timeout",
      "10",
      "--max-time",
      "90",
      "--max-filesize",
      "8388608",
      PDF_URL,
    ]);

    output(&mut curl, MAX_PDF, "`curl` (download pinned USB-IF PDF)")?
  };

  let actual = format!("{:x}", Sha256::digest(&pdf));

  ensure!(actual == HUT_PDF_SHA256, "expected PDF SHA-256 `{HUT_PDF_SHA256}` but got `{actual}`");

  // convert only bytes that passed digest check
  let mut snapshot = tempfile::NamedTempFile::new()?;

  snapshot.write_all(&pdf)?;

  snapshot.flush()?;

  let mut poppler = Command::new("pdftotext");
  poppler.args(["-layout", "-enc", "UTF-8"]).arg(snapshot.path()).arg("-");

  let bytes = output(&mut poppler, MAX_LAYOUT, "`pdftotext` (install Poppler utilities on workspace host)")?;
  String::from_utf8(bytes).context("invalid UTF-8 from `pdftotext`")
}

fn output(command: &mut Command, limit: usize, label: &str) -> Result<Vec<u8>> {
  let mut child = command
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .spawn()
    .with_context(|| format!("start {label}"))?;

  let bytes = read_bounded(child.stdout.take().expect("piped stdout"), limit);

  if bytes.is_err() {
    let _ = child.kill();
  }

  let status = child.wait()?;

  let bytes = bytes.with_context(|| format!("read output of {label}"))?;

  ensure!(status.success(), "failed to run {label}: {status}");

  Ok(bytes)
}
