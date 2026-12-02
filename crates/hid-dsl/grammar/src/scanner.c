#include "tree_sitter/parser.h"

#include <stddef.h>

enum TokenType { BLOCK_COMMENT, RAW_STRING_LITERAL };

void *tree_sitter_hid_external_scanner_create(void) { return NULL; }
void tree_sitter_hid_external_scanner_destroy(void *payload) { (void)payload; }
unsigned tree_sitter_hid_external_scanner_serialize(void *payload, char *buffer) {
  (void)payload;
  (void)buffer;
  return 0;
}
void tree_sitter_hid_external_scanner_deserialize(void *payload, const char *buffer, unsigned length) {
  (void)payload;
  (void)buffer;
  (void)length;
}

static bool take(TSLexer *lexer, int32_t token) {
  if (lexer->lookahead != token) return false;
  lexer->advance(lexer, false);
  return true;
}

static bool scan_comment(TSLexer *lexer) {
  if (!take(lexer, '/') || !take(lexer, '*') || lexer->lookahead == '!') return false;

  if (take(lexer, '*')) {
    if (take(lexer, '/')) return true;
    if (lexer->lookahead != '*') return false;
  }

  unsigned depth = 1;
  while (!lexer->eof(lexer)) {
    if (lexer->lookahead == '/') {
      take(lexer, '/');
      if (take(lexer, '*')) depth++;
    } else if (lexer->lookahead == '*') {
      take(lexer, '*');
      if (take(lexer, '/') && --depth == 0) return true;
    } else {
      lexer->advance(lexer, false);
    }
  }
  return false;
}

static bool scan_raw_string(TSLexer *lexer) {
  if (!take(lexer, 'r')) return false;
  unsigned hashes = 0;
  while (take(lexer, '#')) {
    if (++hashes > 255) return false;
  }
  if (!take(lexer, '"')) return false;

  while (!lexer->eof(lexer)) {
    if (take(lexer, '"')) {
      unsigned closing = 0;
      while (closing < hashes && take(lexer, '#')) closing++;
      if (closing == hashes) return true;
    } else if (take(lexer, '\r')) {
      if (!take(lexer, '\n')) return false;
    } else if (lexer->lookahead == '\0') {
      return false;
    } else {
      lexer->advance(lexer, false);
    }
  }
  return false;
}

static bool is_whitespace(int32_t c) {
  return (c >= '\t' && c <= '\r') || c == ' ' || c == 0x85 ||
    c == 0x200E || c == 0x200F || c == 0x2028 || c == 0x2029;
}

bool tree_sitter_hid_external_scanner_scan(void *payload, TSLexer *lexer, const bool *valid_symbols) {
  (void)payload;
  while (is_whitespace(lexer->lookahead)) lexer->advance(lexer, true);

  if (valid_symbols[BLOCK_COMMENT] && lexer->lookahead == '/' && scan_comment(lexer)) {
    lexer->result_symbol = BLOCK_COMMENT;
    return true;
  }
  if (valid_symbols[RAW_STRING_LITERAL] && lexer->lookahead == 'r' && scan_raw_string(lexer)) {
    lexer->result_symbol = RAW_STRING_LITERAL;
    return true;
  }
  return false;
}
