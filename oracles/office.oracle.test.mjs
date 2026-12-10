/**
 * DOCX text runs, XLSX inline string cells, and DOCX paragraph spacing keep
 * their values across the first save and reopen.
 *
 * Document::open_bytes(&doc.to_bytes()?)  // → the original run text and spacing rule
 * Workbook::open_bytes(&file.save()?)     // → the string supplied to SheetEdit::set_string
 *
 * For every nonempty XML-valid string in a run or cell, the reopened string
 * contains exactly the original characters. A CR followed by LF is two
 * characters. For every paragraph, its line rule survives both with and
 * without an explicit line height. The model preserves those input values.
 * Document::to_bytes, ParagraphProps::line_rule, and SheetEdit::set_string
 * state these contracts. The package's XML spelling is free to vary.
 *
 * The native examples call the Rust APIs. oracle-gaps instruments the JS
 * subprocess boundary. It cannot instrument the Rust writer or reader.
 * Histories cover one run or cell at a time, with up to 32 XML characters.
 */
import { differs, oracleProperty, pass } from '@tanstack/oracles'
import fc from 'fast-check'
import { buildExample, reopen } from './native.mjs'

const docx = buildExample('omnidoc-docx', 'docx_roundtrip')
const xlsx = buildExample('omnidoc-xlsx', 'xlsx_roundtrip')

function observeReopen(observe, executable, args, text) {
  let output
  try {
    output = reopen(executable, args, text)
  } catch (error) {
    output = { error: error.message }
  }
  observe('reopen', output)
}

// The three integer ranges plus XML whitespace are the XML 1.0 Char production.
const codePoint = fc.oneof(
  fc.constantFrom(9, 10, 13, 32, 38, 60, 62),
  fc.integer({ min: 0x20, max: 0xd7ff }),
  fc.integer({ min: 0xe000, max: 0xfffd }),
  fc.integer({ min: 0x10000, max: 0x10ffff }),
)
const xmlChar = codePoint.map(n => String.fromCodePoint(n), c => c.codePointAt(0))
const strings = fc.string({ unit: xmlChar, minLength: 1, maxLength: 32 })
const textCases = [
  ['carriage return', '\r'], ['adjacent CRLF', '\r\n'], ['line feed', '\n'],
  ['tab', '\t'], ['edge spaces', ' x '], ['XML markup', '<&>'], ['astral', '📄'],
]

for (const [format, executable, args, authority] of [
  ['docx', docx, ['text'], 'omnidoc_docx::Document::to_bytes'],
  ['xlsx', xlsx, [], 'omnidoc_xlsx::SheetEdit::set_string and Workbook::open_bytes'],
]) {
  const law = format + ' text'
  oracleProperty({
    id: format + '-text-roundtrip',
    owns: ['oracles/native.mjs#reopen'],
    law: {
      statement: 'For every nonempty XML-valid string, reopening preserves every character.',
      authority,
      limits: 'One text run or inline string cell, up to 32 characters.',
    },
    histories: {
      arbitrary: strings, runs: 32, fixedSeeds: [20261208], bases: 1,
      states: textCases.map(([name]) => name),
      constructed: textCases.map(([name, text]) => ({ name, enters: [name], build: () => text })),
    },
    reached: text => textCases.filter(([, value]) => text.includes(value)).map(([name]) => name),
    model: text => text,
    driver: (text, observe) => observeReopen(observe, executable, args, text),
    check: (_, trace, expected) => differs('reopen', law, trace[0]?.value, expected) ?? pass,
    calibrations: [{
      name: 'missing text', history: { constructed: 'astral' }, law,
      corrupt: () => [{ checkpoint: 'reopen', value: '' }],
    }],
  })
}

const rules = ['Auto', 'Exact', 'AtLeast']
const lineHeight = fc.bigInt({ min: -(2n ** 63n), max: 2n ** 63n - 1n })
  .map(n => n.toString(), s => BigInt(s))
const spacingCases = rules.flatMap(rule => [null, '320'].map(line => ({
  name: rule + (line === null ? ' without height' : ' with height'), rule, line,
})))
const spacing = 'paragraph spacing'
oracleProperty({
  id: 'docx-paragraph-spacing',
  owns: ['oracles/native.mjs#reopen'],
  law: {
    statement: 'For every paragraph, its line rule and optional line height survive reopening.',
    authority: 'omnidoc_docx::Document::to_bytes and ParagraphProps::line_rule',
    limits: 'One paragraph. The height is the signed twip value in the Rust model.',
  },
  histories: {
    arbitrary: fc.record({ rule: fc.constantFrom(...rules), line: fc.option(lineHeight) }),
    runs: 32, fixedSeeds: [20261208], bases: 1,
    states: spacingCases.map(c => c.name),
    constructed: spacingCases.map(({ name, rule, line }) => ({
      name, enters: [name], build: () => ({ rule, line }),
    })),
  },
  reached: ({ rule, line }) => [rule + (line === null ? ' without height' : ' with height')],
  model: ({ rule, line }) => [rule, line].filter(v => v !== null).join(' '),
  driver: ({ rule, line }, observe) => {
    const args = ['spacing', rule]
    if (line !== null) args.push(line)
    observeReopen(observe, docx, args, '')
  },
  check: (_, trace, expected) => differs('reopen', spacing, trace[0]?.value, expected) ?? pass,
  calibrations: [{
    name: 'wrong rule', history: { constructed: 'Auto without height' }, law: spacing,
    corrupt: () => [{ checkpoint: 'reopen', value: 'Exact' }],
  }],
})
