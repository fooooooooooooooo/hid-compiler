use std::collections::BTreeMap;
use std::env;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use hid::generated::{HUT_PDF_SHA256, HUT_VERSION, USAGE_PAGES};
use serde::{Deserialize, Serialize};

mod extract;
mod source;

const SCHEMA: u16 = 1;
const MAX_CACHE: usize = 16 * 1024 * 1024;

#[derive(Default, Serialize, Deserialize)]
pub struct Descriptions {
  usages: BTreeMap<u32, String>,
  families: BTreeMap<u16, String>,
}

#[derive(Serialize, Deserialize)]
struct Cache {
  schema: u16,
  pdf_sha256: String,
  descriptions: Descriptions,
}

impl Descriptions {
  pub fn get(&self, page: u16, id: u16, generated: bool) -> Option<&str> {
    self
      .usages
      .get(&key(page, id))
      .or_else(|| generated.then(|| self.families.get(&page)).flatten())
      .map(String::as_str)
  }

  fn complete(&self) -> bool {
    USAGE_PAGES.iter().all(|page| {
      page
        .usages
        .iter()
        .all(|usage| self.usages.get(&key(page.id, usage.id)).is_some_and(|text| !text.trim().is_empty()))
        && (page.generator.is_none() || self.families.get(&page.id).is_some_and(|text| !text.trim().is_empty()))
    })
  }
}

fn key(page: u16, id: u16) -> u32 {
  u32::from(page) << 16 | u32::from(id)
}

pub fn default_path() -> Option<PathBuf> {
  let root = if cfg!(target_os = "windows") {
    absolute_env("LOCALAPPDATA").map(|path| path.join("Cache"))
  } else if cfg!(target_os = "macos") {
    absolute_env("HOME").map(|path| path.join("Library/Caches"))
  } else {
    absolute_env("XDG_CACHE_HOME").or_else(|| absolute_env("HOME").map(|path| path.join(".cache")))
  }?;

  let (major, minor, patch) = HUT_VERSION;
  Some(root.join("hid-lsp").join(format!("hut-{major}.{minor}.{patch}-v{SCHEMA}.json")))
}

fn absolute_env(name: &str) -> Option<PathBuf> {
  env::var_os(name).map(PathBuf::from).filter(|path| path.is_absolute())
}

pub fn load(path: &Path) -> Result<Option<Descriptions>> {
  let metadata = match fs::metadata(path) {
    Ok(metadata) => metadata,
    Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
    Err(error) => return Err(error.into()),
  };

  ensure!(metadata.is_file(), "not a regular file");
  ensure!(metadata.len() <= MAX_CACHE as u64, "cached HUT descriptions exceed size limit");

  let bytes = read_bounded(File::open(path)?, MAX_CACHE)?;

  let cache: Cache = serde_json::from_slice(&bytes).context("parse HUT description cache")?;
  ensure!(
    cache.schema == SCHEMA && cache.pdf_sha256 == HUT_PDF_SHA256,
    "cache does not match current schema or HID Usage Tables version"
  );
  Ok(Some(cache.descriptions))
}

pub fn install(path: &Path, pdf: Option<&Path>) -> Result<()> {
  if pdf.is_none() && load(path).ok().flatten().is_some_and(|cache| cache.complete()) {
    eprintln!("using existing HUT description cache at `{}`", path.display());
    return Ok(());
  }

  let layout = source::layout(pdf)?;

  let descriptions = extract::extract(&layout).context("extract usage descriptions from HID Usage Tables")?;
  ensure!(descriptions.complete(), "extracted HUT descriptions do not cover compiled catalog");
  let counts = (descriptions.usages.len(), descriptions.families.len());

  let cache = Cache {
    schema: SCHEMA,
    pdf_sha256: HUT_PDF_SHA256.into(),
    descriptions,
  };

  let bytes = serde_json::to_vec(&cache)?;
  ensure!(bytes.len() <= MAX_CACHE, "extracted HUT descriptions exceed cache size limit");

  let dir = path.parent().filter(|dir| !dir.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));

  fs::create_dir_all(dir)?;

  let mut file = tempfile::NamedTempFile::new_in(dir)?;

  io::Write::write_all(&mut file, &bytes)?;

  file.as_file().sync_all()?;

  file.persist(path).with_context(|| format!("publish HUT cache at `{}`", path.display()))?;

  eprintln!("cached {} explicit usages and {} generated families in `{}`", counts.0, counts.1, path.display());

  Ok(())
}

fn read_bounded(input: impl Read, limit: usize) -> Result<Vec<u8>> {
  let mut data = Vec::new();

  input.take(limit as u64 + 1).read_to_end(&mut data)?;

  ensure!(data.len() <= limit, "input exceeds {} MiB limit", limit / (1024 * 1024));

  Ok(data)
}
