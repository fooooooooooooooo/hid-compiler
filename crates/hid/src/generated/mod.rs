#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsageKind {
  Lc,
  Ooc,
  Mc,
  Osc,
  Rtc,
  Sel,
  Sv,
  Sf,
  Dv,
  Df,
  BufferedBytes,
  Nary,
  Ca,
  Cl,
  Cp,
  Us,
  Um,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Usage {
  pub page_id: u16,
  pub id: u16,
  pub name: &'static str,
  pub kinds: &'static [UsageKind],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UsageGenerator {
  pub name_prefix: &'static str,
  pub start_id: u16,
  pub end_id: u16,
  pub kinds: &'static [UsageKind],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UsagePage {
  pub id: u16,
  pub name: &'static str,
  pub usages: &'static [Usage],
  pub generator: Option<UsageGenerator>,
}

macro_rules! usage_page {
  ($page:literal, $page_name:literal, $generator:tt, {
    $($usage:ident = ($id:literal, $name:literal, [$($kind:ident),*]);)*
  }) => {
    $(pub const $usage: $crate::generated::Usage = $crate::generated::Usage {
      page_id: $page,
      id: $id,
      name: $name,
      kinds: &[$($crate::generated::UsageKind::$kind),*],
    };)*

    pub const PAGE: $crate::generated::UsagePage = $crate::generated::UsagePage {
      id: $page,
      name: $page_name,
      usages: &[$($usage),*],
      generator: usage_page!(@generator $generator),
    };
  };
  (@generator []) => { None };
  (@generator [$prefix:literal, $start:literal, $end:literal, [$($kind:ident),*]]) => {
    Some($crate::generated::UsageGenerator {
      name_prefix: $prefix,
      start_id: $start,
      end_id: $end,
      kinds: &[$($crate::generated::UsageKind::$kind),*],
    })
  };
}

mod catalog;
mod pages;

pub use catalog::{HUT_PDF_SHA256, HUT_VERSION, USAGE_PAGES};
pub use pages::*;
