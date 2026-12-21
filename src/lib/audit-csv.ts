// The final line belongs to the wire protocol. Never offer an unverified download.
export async function verifiedAuditCsv(buffer: ArrayBuffer): Promise<Blob> {
  const bytes = new Uint8Array(buffer)
  const end = bytes.lastIndexOf(10, bytes.length - 2) + 1
  const decoder = new TextDecoder('utf-8', { fatal: true })
  const marker = /^#complete,(\d+),([0-9a-f]{64})\n$/.exec(decoder.decode(bytes.subarray(end)))
  if (!marker || !end || end > 64 * 1024 * 1024) throw new Error('Incomplete CSV')
  const body = bytes.subarray(0, end)
  const hash = new Uint8Array(await crypto.subtle.digest('SHA-256', body))
  const digest = Array.from(hash, b => b.toString(16).padStart(2, '0')).join('')
  let quoted = false, rows = -1
  for (const b of body) {
    if (b === 34) quoted = !quoted // doubled quotes toggle twice
    if (!quoted && b === 10) rows++
  }
  if (quoted || rows !== Number(marker[1]) || rows > 100000 || digest !== marker[2]) throw new Error('Invalid CSV')
  return new Blob([body], {type: 'text/csv;charset=utf-8'})
}
