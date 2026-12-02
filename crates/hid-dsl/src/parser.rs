use tree_sitter::Language;
use tree_sitter_language::LanguageFn;

unsafe extern "C" {
  fn tree_sitter_hid() -> *const ();
}

pub fn language() -> Language {
  // safety: this symbol comes from the generated tree-sitter parser
  unsafe { LanguageFn::from_raw(tree_sitter_hid) }.into()
}
