export const latestReleaseUrl = 'https://github.com/CalmBuilder/Super-SAG/releases/latest';
export const latestReleaseApi = 'https://api.github.com/repos/CalmBuilder/Super-SAG/releases/latest';
type Installer = {url: string; size: string; unnotarized?: boolean};
export type DesktopDownloads = {
  version: string;
  macos?: Installer;
  macosIntel?: Installer;
  windows: Installer;
};

function record(value: unknown): Record<string, unknown> {
  if (!value || typeof value !== 'object' || Array.isArray(value)) throw new Error('Invalid release data');
  return value as Record<string, unknown>;
}

export function parseDesktopDownloads(value: unknown): DesktopDownloads {
  const release = record(value);
  if (release.draft !== false || release.prerelease !== false || typeof release.published_at !== 'string' || !release.published_at) throw new Error('Expected a published stable release');
  if (typeof release.tag_name !== 'string' || !/^v(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/.test(release.tag_name)) throw new Error('Invalid desktop release tag');
  if (!Array.isArray(release.assets)) throw new Error('Missing release assets');
  const version = release.tag_name.slice(1);
  const assets = release.assets.map(record);
  function installer(suffix: string, testSuffix?: string): Installer {
    const names = [suffix, ...(testSuffix ? [testSuffix] : [])].map(item => `Super-SAG-${version}-${item}`);
    const groups = names.map(name => assets.filter(asset => asset.name === name));
    if (groups.some(group => group.length > 1)) throw new Error('Missing or duplicate installer');
    const selected = groups.findIndex(group => group.length === 1);
    if (selected < 0) throw new Error('Missing or duplicate installer');
    const name = names[selected];
    const asset = groups[selected][0];
    const url = `https://github.com/CalmBuilder/Super-SAG/releases/download/v${version}/${name}`;
    if (asset.state !== 'uploaded' || asset.browser_download_url !== url || typeof asset.size !== 'number' || !Number.isSafeInteger(asset.size) || asset.size <= 0) throw new Error('Invalid installer metadata');
    return {url, size: `${(asset.size / 1_000_000).toFixed(1)}MB`, ...(selected > 0 ? {unnotarized: true} : {})};
  }
  const macosIntel = assets.some(asset => [`Super-SAG-${version}-macOS-x86_64.dmg`, `Super-SAG-${version}-macOS-x86_64-unsigned-test.dmg`].includes(String(asset.name)))
    ? installer('macOS-x86_64.dmg', 'macOS-x86_64-unsigned-test.dmg') : undefined;
  const macos = assets.some(asset => [`Super-SAG-${version}-macOS-arm64.dmg`, `Super-SAG-${version}-macOS-arm64-unsigned-test.dmg`].includes(String(asset.name)))
    ? installer('macOS-arm64.dmg', 'macOS-arm64-unsigned-test.dmg') : undefined;
  return {version, ...(macos ? {macos} : {}), ...(macosIntel ? {macosIntel} : {}), windows: installer('Windows-x64-setup.exe')};
}
