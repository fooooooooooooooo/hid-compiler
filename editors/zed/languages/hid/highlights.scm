[
  "application" "logical" "physical" "input" "output" "feature"
  "variable" "array" "usage_page" "usage" "exact" "collection"
] @keyword

(raw_page "raw" @function.builtin)

[(line_comment) (block_comment)] @comment
[(string_literal) (raw_string_literal)] @string
(integer_literal) @number
(item_width) @type.builtin
(item_tag) @property

(usage_page_declaration name: (identifier) @type)
(usage_declaration name: (identifier) @constant)
(usage_reference page: (identifier) @type)
(usage_reference usage: (identifier) @constant)
(usage_selector page: (identifier) @type)
(usage_selector usage: (identifier) @constant)
(usage_list (identifier) @constant)
(usage_kind) @constant

(id_property "id" @attribute)
(kinds_property "kinds" @attribute)
(size_property name: _ @attribute)
(range_property name: _ @attribute)
(exponent_property "unit_exponent" @attribute)
[(no_padding) (flag)] @attribute

["#" "!"] @punctuation.special
[":" ";" ","] @punctuation.delimiter
["{" "}" "[" "]" "(" ")"] @punctuation.bracket
["..=" "=" "-"] @operator
