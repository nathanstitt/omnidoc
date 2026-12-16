/**
 * Resaving a DOCX preserves the ID, type, and text of each footnote and
 * endnote. The separator and continuation separator have different IDs
 * across the two Office files. Each body reference still needs its note.
 * Document::open(input)?.save(output)?  // → the same note entries
 *
 * The expectations describe the independently authored Word files in
 * testdata/external/docx. Python reads the saved package XML directly.
 * This checks note entries and text runs. Writer pagination and the
 * appearance of the separator line require a renderer.
 */
import { differs, oracleProperty, pass } from '@tanstack/oracles'
import { buildExample, reopen } from './native.mjs'

const binary = buildExample('omnidoc-docx', 'docx_roundtrip')
const law = 'note identity, type and text'
const examples = [
  { file: 'footnotes', first: -1, text: ' snoska', kind: 'footnote' },
  { file: 'endnotes', first: 0, text: ' XXX', kind: 'endnote' },
]

oracleProperty({
  id: 'docx-note-preservation',
  owns: ['oracles/native.mjs#reopen'],
  law: {
    statement: 'For each footnote and endnote, the first save preserves its ID, type and text.',
    authority: 'Document::to_bytes and testdata/external/docx/{footnotes,endnotes}.docx',
    limits: 'Two Word packages, including the special notes in both parts.',
  },
  histories: examples,
  label: example => example.file,
  model: ({ first, text, kind }) => {
    const separators = { [first]: ['separator', ''], [first + 1]: ['continuationSeparator', ''] }
    const expected = { footnote: { ...separators }, endnote: { ...separators } }
    expected[kind][first + 2] = [null, text]
    return expected
  },
  driver: ({ file }, observe) => {
    const fixture = 'testdata/external/docx/' + file + '.docx'
    observe('saved notes', JSON.parse(reopen('python3', ['oracles/notes.py', binary, fixture], '')))
  },
  check: (_, trace, expected) => differs('saved notes', law, trace[0]?.value, expected) ?? pass,
  calibrations: [{
    name: 'missing notes', history: { enumerated: 0 }, law,
    corrupt: () => [{ checkpoint: 'saved notes', value: {} }],
  }],
})
