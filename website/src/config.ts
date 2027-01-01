export const REPO = "https://github.com/chandan0000001/youtubedownloader";
export const TELEGRAM = "https://t.me/coder_chandan";
export const STABLE = "v0.2.0";
export const RAW =
  "https://raw.githubusercontent.com/chandan0000001/youtubedownloader/v0.2.0";
export const installLinux = `curl -fL \\
  ${RAW}/install.sh \\
  -o install.sh
less install.sh
bash install.sh --version v0.2.0`;
export const installWindows = `Invoke-WebRequest \`
  ${RAW}/install.ps1 \`
  -OutFile install.ps1
Get-Content .\\install.ps1
.\\install.ps1 -Version v0.2.0`;
export const sourceBuild = `git clone --branch v0.2.0 --depth 1 ${REPO}.git
cd youtubedownloader
bash build.sh`;
export const docLinks = [
  ["installation", "Installation & setup"],
  ["cli", "Terminal usage"],
  ["browser", "Browser interface"],
  ["lan", "Mobile & LAN"],
  ["configuration", "Configuration"],
  ["troubleshooting", "Troubleshooting"],
  ["uninstall", "Uninstall"],
  ["lifecycle", "Install, update & remove"],
  ["instagram", "Instagram authentication"],
] as const;
export const routePaths = [
  "/",
  "/download",
  "/showcase",
  "/download/linux",
  "/download/windows",
  "/download/macos",
  "/docs",
  ...docLinks.map(([slug]) => "/docs/" + slug),
  "/changelog",
  "/security",
  "/privacy",
  "/terms",
  "/contact",
  "/support",
];
