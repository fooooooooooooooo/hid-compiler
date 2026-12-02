function commaList(rule) {
  return seq(rule, repeat(seq(',', rule)), optional(','));
}

module.exports = grammar({
  name: 'hid',
  word: $ => $.identifier,
  extras: $ => [/[\t-\r \u0085\u200e\u200f\u2028\u2029]/, $.line_comment, $.block_comment],
  externals: $ => [$.block_comment, $.raw_string_literal],
  conflicts: $ => [[$.block_attributes, $.flag]],

  rules: {
    source_file: $ => choice($.structured_descriptor, $.exact_descriptor),
    structured_descriptor: $ => seq(
      optional($.root_attributes),
      repeat($.usage_page_declaration),
      repeat1($.application),
    ),

    root_attributes: $ => seq('#', '!', '[', $.no_padding, ']'),
    id_attributes: $ => seq('#', '[', $.id_property, optional(','), ']'),
    usage_attributes: $ => seq('#', '[', choice(
      seq($.id_property, ',', $.kinds_property),
      seq($.kinds_property, ',', $.id_property),
    ), optional(','), ']'),
    block_attributes: $ => seq('#', '[', $.no_padding, optional(','), ']'),
    report_attributes: $ => seq('#', '[', choice(
      seq($.id_property, optional(seq(',', $.no_padding))),
      seq($.no_padding, ',', $.id_property),
    ), optional(','), ']'),
    field_attributes: $ => seq('#', '[', commaList(choice(
      $.size_property, $.range_property, $.exponent_property, $.flag,
    )), ']'),
    id_property: $ => seq('id', '(', field('value', $.integer_literal), ')'),
    kinds_property: $ => seq('kinds', '(', commaList(alias($.identifier, $.usage_kind)), ')'),
    no_padding: _ => 'no_padding',
    size_property: $ => seq(
      field('name', choice('bits', 'count', 'unit', 'pad_to')),
      '(', field('value', $.integer_literal), ')',
    ),
    range_property: $ => seq(
      field('name', choice('logical', 'physical')),
      '(', field('value', $.signed_range), ')',
    ),
    exponent_property: $ => seq('unit_exponent', '(', field('value', $._signed_integer), ')'),
    flag: $ => choice($.no_padding, 'relative', 'null_state', 'buffered_bytes', 'legacy_range'),

    usage_page_declaration: $ => seq(
      $.id_attributes, 'usage_page', field('name', $._name),
      '{', repeat1($.usage_declaration), '}',
    ),
    usage_declaration: $ => seq($.usage_attributes, 'usage', field('name', $._name), ';'),
    application: $ => seq(
      optional($.block_attributes), 'application', field('usage', $.usage_reference),
      field('body', $.layout_block),
    ),
    layout_block: $ => seq('{', repeat1(choice($.report, $.layout_collection)), '}'),
    layout_collection: $ => seq($._collection_head, field('body', $.layout_block)),
    field_block: $ => seq('{', repeat1(choice($.report_field, $.field_collection)), '}'),
    field_collection: $ => seq($._collection_head, field('body', $.field_block)),
    _collection_head: $ => seq(optional($.block_attributes), choice(
      seq('application', field('usage', $.usage_reference)),
      seq(choice('logical', 'physical'), optional(field('usage', $.usage_reference))),
    )),
    report: $ => seq(
      optional(choice($.report_attributes, $.block_attributes)),
      field('direction', choice('input', 'output', 'feature')),
      field('body', $.field_block),
    ),
    report_field: $ => seq(
      $.field_attributes, field('kind', choice('variable', 'array')),
      field('usage', $.usage_selector), ';',
    ),

    usage_reference: $ => choice(
      seq(field('page', $._atom), ':', field('usage', $._atom)),
      seq(field('page', $.raw_page), ':', field('usage', $.integer_literal)),
    ),
    usage_selector: $ => choice(
      seq(field('page', $._atom), ':', field('usage', choice($._atom, $.usage_range, $.usage_list))),
      seq(field('page', $.raw_page), ':', field('usage', choice($.integer_literal, $.usage_range, $.raw_usage_list))),
    ),
    raw_page: $ => seq('raw', '(', field('id', $.integer_literal), ')'),
    usage_range: $ => seq(field('start', $.integer_literal), '..=', field('end', $.integer_literal)),
    usage_list: $ => seq('[', commaList($._atom), ']'),
    raw_usage_list: $ => seq('[', commaList($.integer_literal), ']'),
    signed_range: $ => seq(field('start', $._signed_integer), '..=', field('end', $._signed_integer)),
    _signed_integer: $ => choice($.integer_literal, $.negative_integer),
    negative_integer: $ => seq('-', $.integer_literal),
    _atom: $ => choice($._name, $.integer_literal),
    _name: $ => choice($.identifier, $.string_literal, $.raw_string_literal),

    exact_descriptor: $ => seq('exact', '{', repeat1($._exact_statement), '}'),
    _exact_statement: $ => choice($.exact_collection, $.exact_item),
    exact_collection: $ => seq('collection', field('kind', choice('application', 'logical', 'physical')),
      '{', repeat($._exact_statement), '}'),
    exact_item: $ => seq(field('tag', $.item_tag), ':', field('width', $.item_width), '=',
      field('value', $.integer_literal), ';'),
    item_tag: _ => choice(
      'usage_page', 'usage', 'usage_min', 'usage_max', 'logical_min', 'logical_max',
      'report_id', 'report_size', 'report_count', 'input', 'output', 'feature',
      'physical_min', 'physical_max', 'unit_exponent', 'unit',
    ),
    item_width: _ => choice('u8', 'u16', 'u32'),

    identifier: _ => /[a-zA-Z][a-zA-Z0-9_]*|_[a-zA-Z0-9_]+/,
    integer_literal: _ => token(choice(
      /[0-9][0-9_]*/, /0b_*[01][01_]*/, /0o_*[0-7][0-7_]*/, /0x_*[0-9a-fA-F][0-9a-fA-F_]*/,
    )),
    string_literal: _ => token(seq('"', repeat(choice(
      /[^"\\\r\x00]/,
      /\\[nrt0\\'"]/, /\\x[0-7][0-9a-fA-F]/, /\\u\{([0-9a-fA-F]_*){1,6}\}/,
      /\r\n/, /\\\r?\n/,
    )), '"')),
    line_comment: _ => token(choice('//', /\/\/[^/!\n][^\n]*/, /\/\/\/\/[^\n]*/)),
  },
});
