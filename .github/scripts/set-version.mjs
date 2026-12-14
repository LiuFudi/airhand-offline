// 把发布版本（来自 git tag）写进各端的清单文件，只在 CI 的检出目录里改，不提交。
//
//   node .github/scripts/set-version.mjs 0.4.0-1
//
// 版本号只能是 X.Y.Z、X.Y.Z-N 或 X.Y.Z-rc.N：Android 的 versionCode 由它算出（见 android/app/build.gradle.kts 的 appVersionCode）。
// iOS 的 MARKETING_VERSION 只写数字部分（CFBundleShortVersionString 必须是 X.Y.Z），完整版本另外写进 AIRHAND_VERSION
// （检查更新时和发布比较）；其余各端写完整版本（含 -rc.N）。
import { readFileSync, writeFileSync } from "node:fs";

const version = process.argv[2] ?? "";
const m = /^(\d+)\.(\d+)\.(\d+)(?:-(?:rc\.)?\d+)?$/.exec(version);
if (!m) {
  console.error(`expected X.Y.Z, X.Y.Z-N or X.Y.Z-rc.N (e.g. 0.4.0, 0.4.0-1), got "${version}"`);
  process.exit(1);
}
const base = `${m[1]}.${m[2]}.${m[3]}`;
const root = new URL("../../", import.meta.url);

// [文件, 匹配（第 2 组是旧版本号）, 新版本号]；带 g 的替换全部匹配，其余只替换第一处
const targets = [
  // 服务端 / 协议库 / 网页控制台的独立 Cargo 工作区
  ["Cargo.toml", /^(version\s*=\s*")([^"]*)(")/m, version],
  ["web/Cargo.toml", /^(version\s*=\s*")([^"]*)(")/m, version],
  ["crates/airhand-proto/Cargo.toml", /^(version\s*=\s*")([^"]*)(")/m, version],
  ["crates/airhand-link/Cargo.toml", /^(version\s*=\s*")([^"]*)(")/m, version],
  ["crates/airhand-mobile/Cargo.toml", /^(version\s*=\s*")([^"]*)(")/m, version],
  // 桌面版：安装包文件名、程序里显示的版本
  ["client/src-tauri/tauri.conf.json", /("version"\s*:\s*")([^"]*)(")/, version],
  // 桌面版 Rust（config.rs 的 VERSION = CARGO_PKG_VERSION）
  ["client/src-tauri/Cargo.toml", /^(version\s*=\s*")([^"]*)(")/m, version],
  ["client/package.json", /("version"\s*:\s*")([^"]*)(")/, version],
  ["client/package-lock.json", /("name"\s*:\s*"airhand-client",\s*\r?\n\s*"version"\s*:\s*")([^"]*)(")/g, version],
  // Android：versionName 和 APK 文件名
  ["android/app/build.gradle.kts", /^(val appVersion\s*=\s*")([^"]*)(")/m, version],
  ["android/native/Cargo.toml", /^(version\s*=\s*")([^"]*)(")/m, version],
  // iOS
  ["ios/native/Cargo.toml", /^(version\s*=\s*")([^"]*)(")/m, version],
  ["ios/project.yml", /^(\s*MARKETING_VERSION:\s*")([^"]*)(")/m, base],
  ["ios/project.yml", /^(\s*AIRHAND_VERSION:\s*")([^"]*)(")/m, version],
  // 各工作区 lockfile 里的本地包版本。只列本项目自己的包，不能把 `airhand-dock`
  // 这类第三方依赖也改成 Airhand 的发布版本。
  ["Cargo.lock", /(^name = "(?:airhand|airhand-(?:proto|link|mobile|server|web|android|ios))"\r?\nversion = ")([^"]*)(")/gm, version],
  ["web/Cargo.lock", /(^name = "(?:airhand|airhand-(?:proto|link|mobile|server|web|android|ios))"\r?\nversion = ")([^"]*)(")/gm, version],
  ["client/src-tauri/Cargo.lock", /(^name = "(?:airhand|airhand-(?:proto|link|mobile|server|web|android|ios))"\r?\nversion = ")([^"]*)(")/gm, version],
  ["android/native/Cargo.lock", /(^name = "(?:airhand|airhand-(?:proto|link|mobile|server|web|android|ios))"\r?\nversion = ")([^"]*)(")/gm, version],
  ["ios/native/Cargo.lock", /(^name = "(?:airhand|airhand-(?:proto|link|mobile|server|web|android|ios))"\r?\nversion = ")([^"]*)(")/gm, version],
];

for (const [file, pattern, value] of targets) {
  const url = new URL(file, root);
  const text = readFileSync(url, "utf8");
  const found = pattern.exec(text);
  if (!found) {
    console.error(`${file}: version field not found`);
    process.exit(1);
  }
  writeFileSync(url, text.replace(pattern, (_, pre, _old, post) => pre + value + post));
  console.log(`${file}: ${found[2]} -> ${value}`);
}
