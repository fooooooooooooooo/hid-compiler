use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use clap::Parser;
use sha2::{Digest, Sha256};
use tempfile::NamedTempFile;

use crate::hut::Hut;

mod hut;
mod pdf;
mod render;

const MAX_PDF: u64 = 32 * 1024 * 1024;

#[derive(Parser)]
#[command(about = "generate rust usage catalog from usb-if hid usage tables pdf")]
struct Args {
  /// local USB-IF HID Usage Tables PDF
  pdf: PathBuf,
  /// output directory defaults to `crates/hid/src/generated` in this checkout
  #[arg(short, long)]
  output: Option<PathBuf>,
  /// report missing or stale files without writing
  #[arg(long)]
  check: bool,
}

fn main() -> Result<()> {
  let args = Args::parse();

  let output = args
    .output
    .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/hid/src/generated"));

  let mut bytes = Vec::new();

  File::open(&args.pdf)
    .and_then(|file| file.take(MAX_PDF + 1).read_to_end(&mut bytes))
    .with_context(|| format!("could not read `{}`", args.pdf.display()))?;

  ensure!(bytes.len() as u64 <= MAX_PDF, "input PDF `{}` exceeds the size limit", args.pdf.display());

  let json =
    pdf::extract(&bytes).with_context(|| format!("could not extract HID usage data from `{}`", args.pdf.display()))?;

  let mut hut: Hut = serde_json::from_slice(&json).context("could not parse `HidUsageTables.json`")?;

  hut.prepare()?;

  let files = render::files(&hut, Sha256::digest(&bytes).into())?;
  let mut stale = Vec::new();

  for (name, contents) in files {
    let path = output.join(name);

    match fs::read(&path) {
      Ok(current) if current == contents.as_bytes() => continue,
      Ok(_) => {},
      Err(err) if err.kind() == std::io::ErrorKind::NotFound => {},
      Err(err) => return Err(err).with_context(|| format!("could not read `{}`", path.display())),
    }

    if args.check {
      stale.push(path.display().to_string());
    } else {
      write_file(&path, contents.as_bytes()).with_context(|| format!("could not write `{}`", path.display()))?;
    }
  }

  if !stale.is_empty() {
    bail!("missing or stale generated files: {}", stale.join(", "));
  }

  let usage_count: usize = hut.usage_pages.iter().map(|page| page.usage_ids.len()).sum();

  let generator_count = hut.usage_pages.iter().filter(|page| page.usage_id_generator.is_some()).count();

  let status = if args.check { "verified" } else { "generated" };

  eprintln!(
    "{status} hut {}.{}.{}: {} pages, {usage_count} explicit usages, {generator_count} range generators",
    hut.usage_table_version,
    hut.usage_table_revision,
    hut.usage_table_sub_revision_internal,
    hut.usage_pages.len()
  );

  Ok(())
}

fn write_file(path: &Path, contents: &[u8]) -> Result<()> {
  let parent = path.parent().context("output has no parent directory")?;

  fs::create_dir_all(parent)?;

  let mut pending = NamedTempFile::new_in(parent)?;
  pending.write_all(contents)?;
  pending.persist(path)?;

  Ok(())
}
