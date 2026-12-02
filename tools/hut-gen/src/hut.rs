use std::collections::HashSet;

use anyhow::{Result, ensure};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Hut {
  pub usage_table_version: u16,
  pub usage_table_revision: u16,
  pub usage_table_sub_revision_internal: u16,
  pub usage_pages: Vec<Page>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Page {
  pub id: u16,
  pub name: String,
  pub usage_ids: Vec<Usage>,
  pub usage_id_generator: Option<Generator>,
  kind: PageKind,
}

#[derive(Deserialize)]
pub enum PageKind {
  Defined,
  Generated,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Usage {
  pub id: u16,
  pub name: String,
  pub kinds: Vec<Kind>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Generator {
  pub name_prefix: String,
  pub start_usage_id: u16,
  pub end_usage_id: u16,
  pub kinds: Vec<Kind>,
}

#[derive(Debug, Deserialize)]
pub enum Kind {
  #[serde(rename = "LC")]
  Lc,
  #[serde(rename = "OOC")]
  Ooc,
  #[serde(rename = "MC")]
  Mc,
  #[serde(rename = "OSC")]
  Osc,
  #[serde(rename = "RTC")]
  Rtc,
  Sel,
  #[serde(rename = "SV")]
  Sv,
  #[serde(rename = "SF")]
  Sf,
  #[serde(rename = "DV")]
  Dv,
  #[serde(rename = "DF")]
  Df,
  BufferedBytes,
  #[serde(rename = "NAry")]
  Nary,
  #[serde(rename = "CA")]
  Ca,
  #[serde(rename = "CL")]
  Cl,
  #[serde(rename = "CP")]
  Cp,
  #[serde(rename = "US")]
  Us,
  #[serde(rename = "UM")]
  Um,
}

impl Hut {
  pub fn prepare(&mut self) -> Result<()> {
    ensure!(!self.usage_pages.is_empty(), "usage catalog has no pages");
    self.usage_pages.sort_unstable_by_key(|page| page.id);

    validate_entries(self.usage_pages.iter().map(|page| (page.id, page.name.as_str())), "usage catalog")?;

    for page in &mut self.usage_pages {
      page.usage_ids.sort_unstable_by_key(|usage| usage.id);

      validate_entries(page.usage_ids.iter().map(|usage| (usage.id, usage.name.as_str())), &page.name)?;

      ensure!(
        page.usage_ids.iter().all(|usage| !usage.kinds.is_empty()),
        "missing usage kind on page `{}`",
        page.name
      );
      ensure!(
        matches!(page.kind, PageKind::Generated) == page.usage_id_generator.is_some(),
        "range generator does not match the kind of page `{}`",
        page.name
      );

      if let Some(generator) = &page.usage_id_generator {
        ensure!(
          generator.start_usage_id > 0
            && generator.start_usage_id <= generator.end_usage_id
            && !generator.name_prefix.is_empty()
            && !generator.kinds.is_empty(),
          "invalid range generator for page `{}`",
          page.name
        );
      }
    }

    Ok(())
  }
}

fn validate_entries<'a>(entries: impl IntoIterator<Item = (u16, &'a str)>, scope: &str) -> Result<()> {
  let mut ids = HashSet::new();
  let mut names = HashSet::new();

  for (id, name) in entries {
    ensure!(id != 0 && ids.insert(id), "zero or duplicate id {id:#06X} in {scope}");
    ensure!(
      !name.trim().is_empty() && names.insert(name.to_lowercase()),
      "empty or duplicate name {name:?} in {scope}"
    );
  }

  Ok(())
}
