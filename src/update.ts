const LATEST = 'https://api.github.com/repos/TheVino/SnapNotification/releases/latest'

/** Whether `tag` of a release ("v1.10.0") is above `current` ("1.9.2"). */
export function newer(tag: string, current: string): boolean {
  const [a, b] = [tag, current].map((v) => v.replace(/^v/, '').split('.').map(Number))
  const i = [0, 1, 2].find((n) => a[n] !== b[n])
  return i !== undefined && a[i] > b[i]
}

/** The number of a newer version, or null. The only network request of the app, and only on a click. */
export async function checkUpdate(current: string): Promise<string | null> {
  const answer = await fetch(LATEST, { signal: AbortSignal.timeout(10_000), cache: 'no-store' })
  if (!answer.ok) throw new Error(String(answer.status))
  const { tag_name: tag } = (await answer.json()) as { tag_name: string }
  return newer(tag, current) ? tag.replace(/^v/, '') : null
}
