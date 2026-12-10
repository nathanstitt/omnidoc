import { execFileSync } from 'node:child_process'

// Cargo reports the executable path, including custom target directories and
// platform suffixes. A build failure is a setup error before any cases run.
export function buildExample(crate, example) {
  const messages = execFileSync('cargo', [
    'build', '--locked', '-p', crate, '--example', example, '--message-format=json',
  ], { encoding: 'utf8' })
  const artifact = messages.trim().split('\n').map(line => JSON.parse(line))
    .find(message => message.target?.name === example && message.executable)
  if (!artifact) throw new Error(`Cargo did not return an executable for ${example}`)
  return artifact.executable
}

export function reopen(executable, args, text) {
  return execFileSync(executable, args, { input: text, timeout: 10000 }).toString()
}
