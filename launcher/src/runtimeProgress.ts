import type { RuntimeProgress } from './types'

// Installs run sequentially. A render must never select an earlier package.
export function currentRuntime(p: RuntimeProgress): Record<string, RuntimeProgress> {
  return { [p.id]: p }
}

export function runtimeMessage(message: string, en: boolean): string {
  if (en) return message
  return message.replace(/^Connecting: /, 'Conectando: ')
    .replace(/^Downloading /, 'Baixando ')
    .replace(/^Verifying /, 'Verificando ')
    .replace(/^Installing /, 'Instalando ')
    .replace(/ \(official archive\)$/, ' (arquivo oficial)')
}
