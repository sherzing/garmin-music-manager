# Research: desktop app window and packaging (slice 04)

_Researched 2026-12-15. Primary sources only; every claim has its source next to it. "Local check" means a read-only command run on this Ubuntu 26.04.1 machine: `cargo info`, the crates.io API, `cargo metadata`/`cargo tree` on throw-away projects in a scratch folder, `apt-cache`, and the Launchpad API. Crate source was read only for MIT/Apache projects (tauri, tauri-bundler, wry, tao, rfd, cargo-packager, tauri plugins, Omarchy scripts). No GPL/LGPL source was opened._

## What this means for the decision

1. **Tauri 3 is already in alpha.** Tauri 2.13.1 is the current stable release (2026-12-12). Tauri 3.0.0-alpha.7 came out on 2026-12-13, and the 3.x alphas have been shipping since 2026-09-13. Tauri 3 moves the runtime choice into runtime crates (`tauri-runtime-wry` uses GTK 3; a new `tauri-runtime-cef` uses GTK 4). A Tauri 2 app will need a migration within roughly a year. (crates.io API; https://github.com/tauri-apps/tauri/releases/tag/tauri-v3.0.0-alpha.0)
2. **Linux stays on GTK 3 and `webkit2gtk-4.1`, which is packaged everywhere. The minimum Rust version goes up.**
   - Packaged versions: Ubuntu 24.04 and 26.04 at 2.52.6, Arch at 2.54.5-1. (Launchpad API; https://archlinux.org/packages/extra/x86_64/webkit2gtk-4.1/)
   - The repo's `rust-version = "1.90"` must rise: wry 0.58 / tao 0.38 / Tauri 2.13 need 1.92, and the Tauri single-instance and dialog plugins need 1.94. (`cargo info`; https://v2.tauri.app/plugin/single-instance/)
3. **Blocker-class on macOS: App Transport Security.** "In … macOS 14, ATS no longer allows connections to IP addresses by default." Load `http://localhost:<port>/` (the guard already accepts it) and set `NSAllowsLocalNetworking = YES`. (https://developer.apple.com/documentation/bundleresources/information-property-list/nsapptransportsecurity/nsallowslocalnetworking)
4. **Licences: permissive except one file-level MPL crate.**
   - The only non-permissive Rust crate linked in is `option-ext` (MPL-2.0, via `dirs`), in both candidates.
   - Tauri's other MPL crates (`cssparser`, `selectors`) are build-time proc-macro only.
   - The Linux system libraries are LGPL, linked dynamically from the distro in .deb and Arch packages, and bundled only in an AppImage.
   - (local `cargo metadata`/`cargo tree`; https://docs.gtk.org/gtk3/; https://webkitgtk.org/reference/webkit2gtk/stable/)
5. **The packaging tools leave two gaps.**
   - Tauri 2.13 (and cargo-packager) make app, dmg, deb, AppImage and a `pacman` target.
   - The pacman target is only a `.tar.gz` plus `PKGBUILD`; `makepkg`, run as non-root, makes the `.pkg.tar.zst`.
   - On CI the dmg is built plain: `--skip-jenkins` skips the Finder layout (issue #1731, open).
   - (https://v2.tauri.app/blog/tauri-2.13/; https://github.com/tauri-apps/tauri/issues/1731)
6. **Signing with the paid account.**
   - Use a **Developer ID Application** certificate for both the `.app` and the `.dmg`. "Developer ID Installer" is only for `.pkg`.
   - Notarise only the outermost container (the dmg), then staple the dmg.
   - Only the **Account Holder** creates Developer ID certificates.
   - **New:** certificates from the G2 Sub-CA "expire annually and must be renewed each year". The old Sub-CA's certificates stop working on 2027-02-01. Already notarised, timestamped apps keep working.
   - Over ssh, `codesign` fails with `errSecInternalComponent` unless the keychain is unlocked in the same session.
   - No USB entitlement is documented as needed outside the sandbox.
   - (https://developer.apple.com/help/account/certificates/create-developer-id-certificates; https://developer.apple.com/news?id=w4atic4c; https://developer.apple.com/forums/thread/701581; https://developer.apple.com/forums/thread/712005)
7. **Homebrew: a cask for the app, a formula for `gmm serve`.**
   - Homebrew is at 7.0.21 (2026-12-11).
   - Casks that fail Gatekeeper are disabled in homebrew/cask from September 2026 (stated for the official tap only).
   - `--no-quarantine` was deprecated in 5.0.0, and its leftover code was removed on 2026-07-30.
   - Since 6.0.0, third-party taps must be **explicitly trusted** (`brew install user/repo/x` trusts that one item).
   - A notarised dmg is therefore the only smooth cask.
   - A formula's `service do` block can replace the hand-written LaunchAgent (`brew services`).
   - (https://brew.sh/2025/11/12/homebrew-5.0.0; https://brew.sh/2026/06/11/homebrew-6.0.0/; https://github.com/Homebrew/brew/commit/ba25213c814e97221de92852643fd07c5df19e65; https://docs.brew.sh/Formula-Cookbook)
8. **Window tests: Linux headless is easy, macOS is Tauri-only.**
   - `tauri-driver` covers Linux and Windows only.
   - macOS needs WebdriverIO's `tauri-plugin-wdio-webdriver` (MIT) inside a Tauri app; nothing equivalent exists for plain wry.
   - On Ubuntu 26.04 the driver package is `webkitgtk-webdriver`, not the `webkit2gtk-driver` Tauri's doc names.
   - (https://v2.tauri.app/develop/tests/webdriver/; Launchpad API)
9. **A native folder picker is required.** `showDirectoryPicker` has no Safari/WebKit support, and `<input webkitdirectory>` gives only relative paths. Use `rfd` (XDG portal; Omarchy ships `xdg-desktop-portal-gtk`) or Tauri's dialog plugin. (MDN browser-compat-data; https://docs.rs/rfd/0.18.0/rfd/)
10. **Omarchy can already make a launcher.** "Install > Web App" writes `~/.local/share/applications/<Name>.desktop`, which runs Chrome/Chromium `--app=<url>` and accepts `http://` URLs. (https://github.com/omacom/omarchy, `bin/omarchy-webapp-install`)
11. **"Garmin" in the name: Garmin's notices say no without permission.** Garmin's current manual notice (Nov 2026) lists Garmin® and its marks and says "These trademarks may not be used without the express permission of Garmin". No Garmin page found allows "for Garmin"/"compatible with Garmin" wording for third-party desktop software. Connect IQ forbids Garmin branding in app icons without express permission. (https://www8.garmin.com/manuals/webhelp/GUID-708A8F4D-9A78-49CF-9528-DE109BBCC472/EN-US/GUID-3197A9A1-B8DC-40D4-A073-4DFC6757A3E8.html; https://developer.garmin.com/brand-guidelines/connect-iq)
12. **Own name: Wristreel looks free, Tonearm clashes, Wristband is taken on crates.io.**
   - **Tonearm** is an existing GPL music app: a Linux TIDAL client on AUR and Flathub.
   - **Wristband** is a crates.io crate (0.1.4) and a generic word used across many wearables.
   - **Wristreel** has no hits in Homebrew, crates.io, Arch/AUR, Ubuntu or the web.
   - (section 14)

**Assumption in the brief contradicted or sharpened by the sources:** none outright. Three refinements:
- "webkit2gtk-4.1 as the Linux runtime" holds for Tauri 2 and wry today, and also for Tauri 3's wry runtime.
- Loading `http://127.0.0.1` in WKWebView is not a safe default on macOS 14+ (item 3).
- "A Homebrew tap" for a GUI app means a cask. Since Homebrew 6.0 users must trust the tap first, and an unsigned or un-notarised cask goes against Homebrew's direction (item 7). With the paid account this is solvable.
- Developer ID certificates now need yearly renewal (G2), not a multi-year cycle (item 6).
- An Arch "package" from the Tauri or cargo-packager tools is a PKGBUILD plus a tarball, not a finished `.pkg.tar.zst`.

---

## 1. Tauri 2 vs `wry` + `tao` directly

**Short answer.**
- **wry + tao** is the smaller and more direct choice: a window and a web view pointed at the existing server, with nothing else.
- **Tauri 2** adds a bundler (app/dmg/deb/rpm/AppImage/pacman), plugins for single instance, dialogs and an updater, menus/tray glue, and the only documented WebDriver route that includes macOS.
- Tauri costs about twice the crates, a `tauri.conf.json` plus `build.rs`, and a Tauri 3 migration ahead.
- Neither needs Node.

**Versions and licences (crates.io API, local check 2026-12-15)**

| Crate | Latest stable | Date | Licence | MSRV |
|---|---|---|---|---|
| tauri | 2.13.1 (3.0.0-alpha.7 on 2026-12-13) | 2026-12-12 | Apache-2.0 OR MIT | 1.92 (2.x); 1.95 (3.0 alpha) |
| tauri-cli / tauri-bundler | 2.13.1 / 2.11.1 | 2026-12-12 | Apache-2.0 OR MIT | |
| wry | 0.58.2 (0.58.1 yanked) | 2026-11-26 | Apache-2.0 OR MIT | 1.92 |
| tao | 0.38.0 | 2026-11-24 | Apache-2.0 | 1.92 |
| tauri-plugin-single-instance | 2.5.5 | 2026-10-28 | Apache-2.0 OR MIT | 1.94 (doc) |
| tauri-plugin-dialog | 2.9.0 | 2026-11-30 | Apache-2.0 OR MIT | 1.94 (doc) |
| muda (menus) / tray-icon | 0.22.2 / 0.28.0 | | Apache-2.0 OR MIT | |

**Release churn.** wry went from 0.55.0 (2026-03-23) to 0.58.2 (2026-11-26) in 2026, so there were three breaking 0.x bumps in nine months. tao went from 0.35 to 0.38 in the same period (crates.io API). Tauri 2.x is semver-stable within 2.x.

**What Tauri brings that wry/tao lack** (the sources are the Tauri docs pages cited):
- **Bundler:** `.app`, `.dmg`, `.deb`, `.rpm`, AppImage and `pacman` from one config (`tauri build --bundles …`; https://v2.tauri.app/reference/cli/). With wry/tao you add cargo-packager (the same lineage, MIT/Apache, and it handles non-Tauri apps; its README lists wry examples) or cargo-deb/cargo-bundle (section 4).
- **Single instance:** D-Bus on Linux; the macOS implementation uses a Unix socket under `/tmp` (plugin source `platform_impl/macos.rs`; https://v2.tauri.app/plugin/single-instance/).
- **Dialogs:** the plugin wraps `rfd`. With wry you use `rfd` directly (section 9).
- **Updater:** `tauri-plugin-updater`. There is no equivalent in wry/tao; cargo-packager has an updater crate (its README calls it a "packager, bundler and updater").
- **Menus/tray:** Tauri wraps `muda` and `tray-icon`, which you can also use directly with tao.
- **WebDriver on macOS:** only via the WebdriverIO plugin for Tauri (section 6).

**What wry/tao bring that Tauri lacks.**
- A smaller tree. Normal (linked) dependencies, counted with `cargo metadata` and including `rfd`: wry + tao + rfd is 142 crates on Linux x86_64 and 78 on aarch64-apple-darwin. Tauri + the single-instance and dialog plugins is 282 on Linux and 220 on macOS.
- No config file and no `build.rs` codegen.
- Direct control of the event loop.

**How each is told to show the server's page.**
- **wry:** `WebViewBuilder::new().with_url("http://localhost:PORT/")`, then `.build(&window)`. On Linux, use `.build_gtk(window.gtk_window())` with tao for Wayland support. The README says: "If you also want to support Wayland too, then we recommend you use `WebViewBuilderExtUnix::build_gtk`" (https://github.com/tauri-apps/wry; wry 0.58.2 `src/lib.rs`). The tao `EventLoop` "must be created on the main thread" (tao 0.38.0 `src/event_loop.rs`), so the tokio server runs on other threads.
- **Tauri:** create the window in Rust with `WebviewUrl::External(url)`. That variant is "An external URL. Must use either the `http` or `https` schemes" (tauri-utils 2.11.1 `config.rs`). `build.frontendDist` can be "an external URL … in which case no assets are embedded" (https://v2.tauri.app/reference/config/).
- **Tauri IPC is not exposed to remote URLs.** "By default the API is only accessible to bundled code shipped with the Tauri App"; remote access needs a capability with `remote.urls` (https://v2.tauri.app/security/capabilities/). The page here needs no IPC; it keeps using its JSON API.

**Tauri without JavaScript tooling.**
- Install with `cargo install tauri-cli --version "^2.0.0" --locked`, then use `cargo tauri build` (https://v2.tauri.app/reference/cli/).
- Only `identifier` is a required key in `tauri.conf.json` (https://v2.tauri.app/reference/config/).
- `beforeBuildCommand` is described as what "usually builds your frontend". Whether `tauri build` runs with no `frontendDist` at all is **not confirmed**. Setting `frontendDist` to a URL or a tiny folder is the documented path.

**Build time and binary size.** No numbers are documented.
- Tauri's size page only recommends `lto = true`, `opt-level = "s"`, `codegen-units = 1`, `panic = "abort"` and `strip = true` (https://v2.tauri.app/concept/size/).
- The AppImage page says bundling all dependencies moves size "from the 2-6 MB range to 70+ MB" (https://v2.tauri.app/distribute/appimage/).

**Plain `http://localhost` in the web views.**
- **macOS ATS** (https://developer.apple.com/documentation/bundleresources/information-property-list/nsapptransportsecurity/nsallowslocalnetworking):
  - "`NSAllowsLocalNetworking` … controls whether ATS allows your app to connect to unqualified domains, `.local` domains, and IP addresses."
  - "In iOS 17, iPadOS 17, and macOS 14, ATS no longer allows connections to IP addresses by default."
  - Apple recommends setting the key "as a declaration of intent … even if you don't support older OS versions."
  - ATS covers the URL loading system; there is a separate `NSAllowsArbitraryLoadsInWebContent` key for web views (https://developer.apple.com/documentation/bundleresources/information-property-list/nsapptransportsecurity).
  - Conclusion: use `localhost` and set `NSAllowsLocalNetworking`. Whether WKWebView exempts `127.0.0.1` is **not confirmed**. Tauri's macOS bundle page does not cover ATS (https://v2.tauri.app/distribute/macos-application-bundle/).
- **Storage per origin:** an origin is scheme + host + port, and "Web Storage and IndexedDB are separated by origin" (https://developer.mozilla.org/en-US/docs/Web/Security/Same-origin_policy). A random port per start means `localStorage` starts empty each time. Switching between `127.0.0.1` and `localhost` also changes the origin. The page should not rely on `localStorage`, or the port must stay fixed.
- **Mixed content:** not an issue while everything is `http://localhost`. There is no specific WKWebView or WebKitGTK documentation about it (**not confirmed**).

## 2. Licences of what is compiled in and linked

**Short answer.**
- **Rust crates:** all permissive, except `option-ext` (MPL-2.0) in both candidates. Tauri also has MPL-2.0 crates, but only in its build-time proc-macro.
- **Linux system libraries:** LGPL. They are linked dynamically from the distro in .deb and Arch packages, and bundled inside an AppImage.

**Rust crates linked into the binary.** Local `cargo metadata --filter-platform <target>` on throw-away projects: wry 0.58.2 + tao 0.38.0 + rfd 0.18.0, and tauri 2.13.1 + single-instance 2.5.5 + dialog 2.9.0.

| Licence expression | wry+tao+rfd | Tauri set |
|---|---|---|
| MIT and/or Apache-2.0 (incl. LLVM-exception, Zlib options) | almost all | almost all |
| Unicode-3.0 (`icu_*`, `zerovec`, …, via `url`) | 18 crates | 18 crates |
| ISC (`libloading`) | 1 | 1 |
| BSD-3-Clause (`brotli`, `alloc-*`) | none | 3 |
| Zlib (`foldhash`, `zlib-rs`) | none | 2 |
| Unlicense OR MIT, CC0/MIT-0/Apache | 1 | several |
| **MPL-2.0** | `option-ext` (via `dirs` → `dirs-sys`) | `option-ext`; plus `cssparser`, `cssparser-macros`, `selectors`, `dtoa-short` |

**Where Tauri's MPL crates come from.** `cargo tree -i cssparser` gives the path: `cssparser` ← `dom_query` ← `tauri-utils[build-2]` ← `tauri-codegen` ← `tauri-macros (proc-macro)`. A proc-macro runs in the compiler and is not linked into the app (inferred from how Cargo builds proc-macros). At run time, Tauri pulls `dom_query` only with its `webview-data-url` feature (tauri 2.13.1 `Cargo.toml`).

**No GPL or LGPL Rust crates.**
- The `gtk-rs` bindings (`gtk` 0.19, `webkit2gtk` 3.1, `javascriptcore-rs` 2.1, `soup3` 0.9) are MIT, and so is `dlopen2` 0.9 (`cargo info`).
- `dbus`/`libdbus-sys` are "Apache-2.0/MIT", but they link the system `libdbus`. On Linux, tao pulls them through its `dbus` feature.

**MPL-2.0 obligation** (general reading, not legal advice): MPL-2.0 is file-level copyleft. The MPL files must stay available in source form; the rest of the program can stay MIT.

**System libraries on Linux** (dynamic, from the distro):
- WebKitGTK `libwebkit2gtk-4.1-0`: "BSD, LGPL-2.1" (https://webkitgtk.org/reference/webkit2gtk/stable/). Arch lists many licences, starting with "AFL-2.0 OR GPL-2.0-or-later, Apache-2.0 …" (https://archlinux.org/packages/extra/x86_64/webkit2gtk-4.1/).
- GTK 3: "LGPL-2.1-or-later" (https://docs.gtk.org/gtk3/).
- libsoup 3 and JavaScriptCore come in as WebKitGTK dependencies. libsoup's licence statement was **not checked** at its own project page.
- Ubuntu 26.04 `libwebkit2gtk-4.1-0` Depends include `libgtk-3-0t64`, `libsoup-3.0-0`, `libjavascriptcoregtk-4.1-0`, GStreamer, `bubblewrap`, `xdg-dbus-proxy` (`apt-cache show`, local check).

**Bundling by format.**
- `.deb` and Arch packages declare dependencies and ship nothing of these libraries. Tauri's defaults are `libwebkit2gtk-4.1-0` and `libgtk-3-0` (https://v2.tauri.app/distribute/debian/), and its pacman target defaults to `depends: gtk3, webkit2gtk-4.1>=2.40` (tauri-bundler 2.11.1 `pacman.rs`).
- AppImage "bundles all dependencies" (https://v2.tauri.app/distribute/appimage/). The tauri-bundler AppImage code copies WebKitGTK 4.1 helper files (`linuxdeploy.rs`), so an AppImage redistributes LGPL libraries.

**macOS:** WKWebView and AppKit are system frameworks. Nothing is bundled.

## 3. System requirements

**Short answer.**
- **macOS:** the Rust arm64 target needs macOS 11 Big Sur or later. Tauri writes `LSMinimumSystemVersion` 10.13 by default, which is moot on arm64.
- **Linux:** `webkit2gtk-4.1` (GTK 3) is still what both candidates need, and it is packaged on every target distro.

**macOS.**
- "The minimum supported version is … macOS 11.0 Big Sur on ARM64" (https://doc.rust-lang.org/rustc/platform-support/apple-darwin.html).
- Tauri: "By default your Tauri application supports macOS 10.13 and above"; this is configurable via `bundle > macOS > minimumSystemVersion` (https://v2.tauri.app/distribute/macos-application-bundle/).
- wry's WKWebView code marks some features as needing macOS 11, 11.3 or 14 (comments in wry 0.58.2 `src/wkwebview/mod.rs`).
- wry and tao do not document a single minimum (https://github.com/tauri-apps/wry).

**Linux packages.**

| Distro | Runtime | Dev files | WebDriver | Version |
|---|---|---|---|---|
| Ubuntu 24.04 (noble) | `libwebkit2gtk-4.1-0` | `libwebkit2gtk-4.1-dev` | `webkit2gtk-driver` | 2.52.6-0ubuntu0.24.04.2 (noble-updates, 2026-11-17) |
| Ubuntu 26.04 (resolute) | `libwebkit2gtk-4.1-0` | `libwebkit2gtk-4.1-dev` | **`webkitgtk-webdriver`** (`webkit2gtk-driver` has no candidate) | 2.52.6-0ubuntu0.26.04.2 |
| Arch | `webkit2gtk-4.1` (includes headers) | same | not confirmed which package ships `WebKitWebDriver` | 2.54.5-1, built 2026-12-14 |

Sources: Launchpad API published sources/binaries for noble and resolute; `apt-cache policy` locally; https://archlinux.org/packages/?q=webkit. Ubuntu 26.04 also offers `libwebkitgtk-6.0-4` / `-dev` (GTK 4), at the same version.

**Build packages named by Tauri** (https://v2.tauri.app/start/prerequisites/):
- **Ubuntu:** `libwebkit2gtk-4.1-dev build-essential curl wget file libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev`.
- **Arch:** `webkit2gtk-4.1 base-devel curl wget file openssl appmenu-gtk-module libappindicator-gtk3 librsvg xdotool`.
- **wry alone:** `libwebkit2gtk-4.1-dev` (Ubuntu) or `webkit2gtk-4.1` (Arch) (https://github.com/tauri-apps/wry).

**Is 4.1 still the API?** Yes.
- `webkit2gtk-sys` 3.1.0 (2026-12-02) declares pkg-config `webkit2gtk-4.1` (local check).
- Tauri 2.13 updated only the GTK 3 bindings (https://v2.tauri.app/blog/tauri-2.13/).
- Tauri 3's `tauri-runtime-wry` "enables gtk3"; GTK 4 comes only with the new CEF (Chromium) runtime (https://github.com/tauri-apps/tauri/releases/tag/tauri-v3.0.0-alpha.0).
- Upstream lists webkit2gtk-4.1 among the API versions "currently supported" (https://blogs.gnome.org/mcatanzaro/2025/04/28/webkitgtk-api-versions/).
- No end-of-life date for 4.1 was found (**not confirmed**). The 4.0 (libsoup 2) API was removed in 2.52 (https://webkitgtk.org/2025/10/07/webkitgtk-soup2-deprecation.html).

**Upstream WebKitGTK support window.** WebKit supports Ubuntu 24.04 until 2027-04-23; 26.04 is "TBD" (https://docs.webkit.org/Ports/WebKitGTK%20and%20WPE%20WebKit/DependenciesPolicy.html).

## 4. Packaging tools

**Short answer.**
- **With Tauri:** `cargo tauri build` makes all four formats. The Arch output is a PKGBUILD plus a tarball for `makepkg`.
- **With wry/tao:** cargo-packager covers the same formats for any binary.
- **Alternatives:** cargo-deb (very solid, deb only) and cargo-bundle (self-described "very early alpha").
- **DMG on CI:** builds, but without the styled layout.

| Tool | Licence | Version, date | Non-Tauri binary? | Formats |
|---|---|---|---|---|
| tauri-cli / tauri-bundler | Apache-2.0 OR MIT | 2.13.1 / 2.11.1, 2026-12-12 | `tauri build` expects a Tauri project. The bundler is a library crate; using it standalone is **not documented** | app, dmg, deb, rpm, appimage, pacman (`--bundles`; https://v2.tauri.app/reference/cli/) |
| cargo-packager | Apache-2.0 OR MIT | 0.11.8, 2025-11-27 (repo pushed 2026-12-13) | Yes, configured in `[package.metadata.packager]`; examples include wry, egui, slint (https://github.com/crabnebula-dev/cargo-packager) | app, dmg, deb, AppImage, pacman (.tar.gz + PKGBUILD), nsis, wix |
| cargo-bundle | MIT OR Apache-2.0 | 0.12.0, 2026-09-20 | Yes, `[package.metadata.bundle]`; "Very early alpha" (https://github.com/burtonageo/cargo-bundle) | osx .app, deb, AppImage, rpm (inconsistent docs), msi |
| cargo-deb | MIT | 3.8.0, 2026-09-01 | Yes, `[package.metadata.deb]`, `depends = "$auto"` (https://github.com/kornelski/cargo-deb) | deb only |

**Build machine.**
- **dmg:** needs macOS. Both tauri-bundler and cargo-packager drive a bundled `create-dmg` script (`bundle_dmg.sh`, from source). The window styling uses Finder via `osascript`, which needs Automation permission (tauri-bundler `dmg/mod.rs` comment, issue #3055). On CI both add `--skip-jenkins`, which gives a plain but working dmg. `TAURI_BUNDLER_DMG_IGNORE_CI=true` forces styling (https://github.com/tauri-apps/tauri/issues/1731, open; https://v2.tauri.app/distribute/dmg/).
- **deb:** build "on the oldest system you plan to support" because of glibc (https://v2.tauri.app/distribute/debian/). cargo-deb lists `dpkg`, `dpkg-dev` and `liblzma-dev` as optional.
- **Arch:** Tauri's and cargo-packager's pacman targets only write a `.tar.gz`, `PKGBUILD` and `.SRCINFO` (source of both). For a `.pkg.tar.zst` you run `makepkg`, and "exit code 10: User attempted to run makepkg as root" (https://man.archlinux.org/man/makepkg.8). Tauri's AUR guide repackages the `.deb` and lists the required depends: `cairo, desktop-file-utils, gdk-pixbuf2, glib2, gtk3, hicolor-icon-theme, libsoup, pango, webkit2gtk-4.1` (https://v2.tauri.app/distribute/aur/).
- **AppImage:** linuxdeploy cannot cross-compile, so ARM AppImages need ARM runners (https://v2.tauri.app/distribute/appimage/).

**GitHub-hosted runners** (https://docs.github.com/en/actions/reference/runners/github-hosted-runners):

| Platform | Labels |
|---|---|
| Linux x64 | `ubuntu-22.04`, `ubuntu-24.04`, `ubuntu-26.04`, `ubuntu-latest` |
| Linux arm64 | `ubuntu-22.04-arm`, `ubuntu-24.04-arm`, `ubuntu-26.04-arm` (free for public repositories, billed for private ones) |
| macOS arm64 (M1) | `macos-15`, `macos-26`, `macos-latest`, `xcode-27` |
| macOS Intel | `macos-15-intel`, `macos-26-intel` |

**Arch packages in Actions.** Run the job in a container (`jobs.<id>.container.image`; https://docs.github.com/en/actions/how-tos/write-workflows/choose-where-workflows-run/run-jobs-in-a-container). Use the Docker Official Image `archlinux:base-devel`. It is amd64 only and regenerated weekly, so run `pacman -Syu` after `FROM` (https://hub.docker.com/_/archlinux). `makepkg` must run as a non-root user inside the container. There is no official Arch arm64 image.

## 5. macOS without a paid developer account

**Short answer.**
- An ad-hoc-signed app from a downloaded or AirDropped dmg is blocked on first open.
- Since Sequoia the only documented way past the block is Privacy & Security → Open Anyway, plus the login password.
- `xattr` is not an Apple-documented user path.
- Proper distribution costs $99 per year and needs Developer ID, hardened runtime, notarisation and stapling.
- No USB entitlement is documented as needed outside the sandbox (inferred).

**Facts.**
- **Signing on Apple silicon:** "A Mac with Apple silicon doesn't permit native arm64 code to execute unless a valid signature is attached." An ad hoc signature counts: it is "an unauthenticated measurement of the binary" (https://support.apple.com/guide/security/secebb113be1/web). Apple's linker ad-hoc signs arm64 output (Big Sur Universal Apps release note, seen only via a secondary copy, **not confirmed** at Apple). The repo's current `setup.sh` relies on this and on `xattr`.
- **Quarantine covers AirDrop:** apps "downloaded from the internet or transferred with AirDrop" are quarantined (https://developer.apple.com/documentation/security/notarizing-macos-software-before-distribution).
- **No Control-click override since Sequoia:** "In macOS Sequoia, users will no longer be able to Control-click to override Gatekeeper … They'll need to visit System Settings > Privacy & Security" (2024-08-06, https://developer.apple.com/news/?id=saqachfa).
- **Current steps** (Mac User Guide, served for `/mac/27`, i.e. macOS 27; https://support.apple.com/guide/mac-help/open-a-mac-app-from-an-unknown-developer-mh40616/mac):
  1. System Settings → Privacy & Security.
  2. Under Security, click Open.
  3. Click Open Anyway. It is "available for about an hour after you try to open the app".
  4. Enter your login password.

  The Apple support article 102445 gives the same Open Anyway flow (https://support.apple.com/en-us/102445).
- **Unsigned vs "damaged":** Tauri's docs say that without signing, browser-downloaded apps can show a warning that the app "is broken" and won't start. Ad-hoc signing still requires approval in Privacy & Security (https://v2.tauri.app/distribute/sign/macos/). Apple's own wording for a fully unsigned arm64 app is **not confirmed**.
- **`xattr -d com.apple.quarantine`:** not in Apple's documentation. Apple DTS on the developer forums says the quarantine attribute "is not documented as API" (https://developer.apple.com/forums/thread/851710). Treat it as unofficial.
- **Proper distribution:**
  - Apple Developer Program costs $99 per year and covers Developer ID plus notarisation (https://developer.apple.com/programs/).
  - The notary service requires: a Developer ID certificate; the hardened runtime; a secure timestamp; no `get-task-allow`; and `notarytool` (`altool` has not been accepted since 2023-11-01). Then `xcrun stapler staple` the app/dmg (https://developer.apple.com/documentation/security/notarizing-macos-software-before-distribution; https://developer.apple.com/documentation/security/customizing-the-notarization-workflow).
  - Tauri reads `APPLE_SIGNING_IDENTITY`, `APPLE_CERTIFICATE`, `APPLE_ID`/`APPLE_PASSWORD`/`APPLE_TEAM_ID` or `APPLE_API_*`. It supports `"signingIdentity": "-"` for ad-hoc signing (https://v2.tauri.app/distribute/sign/macos/).
- **USB under the hardened runtime:**
  - The hardened-runtime "Resource Access" list contains audio-input, camera, location, addressbook, calendars, photos-library and apple-events, with no USB entry (https://developer.apple.com/documentation/security/hardened-runtime).
  - `com.apple.security.device.usb` is described as letting "your sandboxed app … interact with USB devices" (https://developer.apple.com/documentation/bundleresources/entitlements/com.apple.security.device.usb).
  - Inferred: a non-sandboxed, hardened-runtime app using IOKit as `nusb` does needs no entitlement. **Not confirmed** by an Apple statement or by nusb's docs.

## 6. Automated tests of the window

**Short answer.**
- **Linux:** testable headless with `tauri-driver` + `WebKitWebDriver` + `xvfb`.
- **macOS:** only via WebdriverIO's embedded plugin inside a Tauri app.
- **wry:** there is no test tooling. wry does expose WebKitGTK's automation switch.
- **The existing 61 CDP flows** cannot drive WebKit. They keep their value against the same page in Chrome.

**Tauri.**
- "tauri-driver … only Windows and Linux are supported on desktop … macOS has no WKWebView driver tool available."
- The recommended `@wdio/tauri-service` "works on Windows, Linux, and macOS" through "an embedded WebDriver server inside your app". This needs the `tauri-plugin-wdio-webdriver` crate (https://v2.tauri.app/develop/tests/webdriver/; https://webdriver.io/docs/desktop-testing/tauri).
- `tauri-plugin-wdio-webdriver`: MIT, latest 2.0.0-next.1 (2026-12-03), repository webdriverio/desktop-mobile (crates.io API).
- WebdriverIO runs on Node. The page does not say so explicitly, but the setup is npm and `wdio.conf.ts`.
- CrabNebula's macOS driver needs a paid API key (same Tauri page).
- `tauri-driver` 2.2.0 (2026-11-28), Apache-2.0 OR MIT (crates.io).

**Linux CI.**
- Tauri's example installs `libwebkit2gtk-4.1-dev libayatana-appindicator3-dev webkit2gtk-driver xvfb` and runs the tests under `xvfb-run` (https://v2.tauri.app/develop/tests/webdriver/ci/).
- On Ubuntu 26.04 the driver package is `webkitgtk-webdriver` 2.52.6 (Launchpad, local `apt-cache`); on 24.04 it is `webkit2gtk-driver`.

**wry directly.**
- wry has `WebContext::set_allows_automation(flag)`, which maps to WebKitGTK's automation-allowed setting (wry 0.58.2 `src/web_context.rs`, `src/webkitgtk/web_context.rs`).
- That makes a wry app drivable by `WebKitWebDriver` on Linux in principle, but no documented harness exists (**not confirmed** end to end).
- On macOS there is no documented way to drive a WKWebView inside a third-party app other than the in-app WebdriverIO plugin (Tauri only).

**Playwright WebKit.**
- Apache-2.0; latest v1.66.0, 2026-12-10 (GitHub API).
- Its WebKit is "derived from the latest WebKit main branch sources", ahead of Safari. Playwright does not claim equivalence with WKWebView or WebKitGTK (https://playwright.dev/docs/browsers).
- The existing suite could run against Playwright WebKit as an approximation of engine behaviour. It uses chromiumoxide/CDP today, so this would need a second driver.

## 7. Linux desktop integration

**Short answer.** Install three things:
- `/usr/share/applications/<reverse-dns>.desktop` with `Type`, `Name`, `Exec`, `Icon` (and `StartupWMClass` matching the window).
- At least a 48×48 PNG at `/usr/share/icons/hicolor/48x48/apps/`, ideally also a `scalable` SVG.
- Dependencies: the web view as a hard dependency (`Depends` / `depends`), ffmpeg as soft (`Recommends` / `optdepends`).

**Desktop entry and icons.**
- Desktop entry spec 1.5: `Type` and `Name` are required. `Exec` is required unless `DBusActivatable=true`. `Icon`, `Categories`, `Terminal` and `StartupWMClass` are optional (https://specifications.freedesktop.org/desktop-entry/latest/recognized-keys.html).
- Files go in an `applications` subdirectory of an `$XDG_DATA_DIRS` entry, e.g. `/usr/share/applications/`. Names should be reverse-DNS, e.g. `org.example.FooViewer.desktop` (https://specifications.freedesktop.org/desktop-entry/latest/file-naming.html).
- Icon theme spec 0.13: "Minimally you should install a 48x48 icon in the hicolor theme" at `$prefix/share/icons/hicolor/48x48/apps`. An SVG at `…/scalable/apps` is optional (https://specifications.freedesktop.org/icon-theme/latest/).
- Tauri's `.deb` "sets your app's icons and generates a Desktop file". A custom template is possible via `bundle.linux.deb.desktopTemplate` (https://v2.tauri.app/distribute/debian/; https://v2.tauri.app/reference/config/).

**Dependencies.**
- Debian Policy 4.7.4.1 §7.2: `Depends` "declares an absolute dependency"; `Recommends` "a strong, but not absolute, dependency" (installed by default by apt); `Suggests` is weaker (https://www.debian.org/doc/debian-policy/ch-relationships.html).
- Tauri has `bundle.linux.deb.depends` and `recommends` keys (https://v2.tauri.app/reference/config/; tauri-bundler `debian.rs` writes both fields).
- Arch PKGBUILD: `depends` is "packages this package depends on to run". `optdepends` is written as `'ffmpeg: convert files the watch cannot play'`, and "pacman does not use these during dependency resolution" (https://man.archlinux.org/man/PKGBUILD.5).
- Ubuntu 26.04's GTK package is `libgtk-3-0t64`, which `Provides: libgtk-3-0`, so Tauri's default dependency name still resolves (local `apt-cache show`).

**WebKitGTK on Wayland/NVIDIA** (https://v2.tauri.app/develop/debug/linux-graphics/; tracked in tauri-apps/tauri#9394):
- **Symptoms:** blank or white window, flicker, crash on resize, "AcceleratedSurfaceDMABuf was unable to construct a complete framebuffer", "Error 71 (Protocol error) dispatching to Wayland display".
- **Workarounds, in the order Tauri gives them:**
  1. `nvidia_drm.modeset=1` (drivers older than 545).
  2. `__NV_DISABLE_EXPLICIT_SYNC=1`.
  3. `WEBKIT_DISABLE_DMABUF_RENDERER=1` (disables the fast path).
  4. `WEBKIT_DISABLE_COMPOSITING_MODE=1` (last resort).
- **Applying them in code:** set them in `main()` before any thread starts, because `set_var` is `unsafe` in edition 2024. Do not ship them unconditionally.
- No Hyprland-specific note was found. The Arch wiki blocked automated reads (**not checked**). Omarchy offers NVIDIA driver packages (`install/omarchy-other.packages`).

## 8. Omarchy

**Short answer.**
- **Web apps:** Omarchy menu → Install → Web App (`Super + Alt + Space`), or `omarchy-webapp-install <name> <url> <icon>`. It writes a user `.desktop` file that opens the URL in Chrome/Chromium `--app` mode.
- **Packages:** users install through the Omarchy menu or `omarchy pkg add` (pacman), or Install → AUR (yay).

**Facts.**
- **The manual:** "Install > Web App" asks for name, URL and icon. The app then appears in the launcher (`Super + Space`) in "a frameless web-app window" (https://learn.omacom.io/2/the-omarchy-manual).
- **What the script does** (`bin/omarchy-webapp-install`, repo https://github.com/omacom/omarchy, MIT, release v4.6.1 on 2026-12-10, default branch `quattro`):
  - writes `~/.local/share/applications/<Name>.desktop` with `Exec=omarchy-launch-webapp "<url>"` and `StartupWMClass`;
  - puts the icon in `~/.local/share/icons/hicolor/256x256/apps`;
  - accepts `http` or `https` URLs only.
- **The browser** (`bin/omarchy-launch-webapp`): it uses the default browser if that is Chromium-based, otherwise `google-chrome` or `chromium`, with `--app=<url>`. The script says "New installs have Chrome", and `google-chrome` is in `install/omarchy-base.packages`.
- **What this means:** on Omarchy, `gmm serve` plus a web-app entry pointing at `http://localhost:8377/` already gives a launcher and window, with no WebKitGTK involved.
- **Packages:**
  - Install → Package (or `omarchy pkg add <pkg>`, which runs `sudo pacman -S --noconfirm --needed`).
  - Install → AUR (runs `yay -S`; the manual warns the AUR is not vetted).
  - Update → Omarchy also updates AUR packages.
  - Sources: manual; `bin/omarchy-pkg-add`, `bin/omarchy-pkg-aur-add`, `bin/omarchy-pkg-aur-install`.
- **Base packages** include `xdg-desktop-portal-gtk`, `xdg-desktop-portal-hyprland`, `ffmpeg` and `yay` (`install/omarchy-base.packages`). Whether `webkit2gtk-4.1` is preinstalled on Omarchy is **not confirmed**: it is not in the base list, but could come in as a dependency.
- A local `.pkg.tar.zst` installs with `pacman -U`. That command was not quoted from the Omarchy manual.

## 9. Native folder picker

**Short answer.**
- **wry path:** `rfd` 0.18. Its default XDG portal backend works on Omarchy because the GTK portal is installed. On macOS, call it on the main thread.
- **Tauri path:** `tauri-plugin-dialog`'s `blocking_pick_folder()`. Its default on Linux is rfd's GTK 3 backend.
- **In-page picking** cannot give a path.

**rfd.**
- MIT; 0.18.0 (2026-11-07); MSRV 1.92 (`cargo info`). Default features are `xdg-portal` and `wayland` (rfd 0.18.0 `Cargo.toml`).
- **XDG portal backend:** "uses either a GTK or KDE file dialog" and needs `libdbus`. It falls back to Zenity. "The wlroots portal backend does not implement the D-Bus API that RFD requires" (https://docs.rs/rfd/0.18.0/rfd/).
- **GTK backend:** used with `default-features = false` plus `gtk3` (or `gtk4`). It needs GTK headers at build time.
- **macOS:** call it from the main thread. "Non-windowed apps will never be able to spawn async dialogs or from threads other than the main thread" (same page).
- **Hyprland:** xdg-desktop-portal-hyprland has no file picker. The Hyprland wiki recommends installing `xdg-desktop-portal-gtk` alongside it; the fallback is `default = hyprland;gtk` (https://wiki.hypr.land/0.54.0/hypr-ecosystem/xdg-desktop-portal-hyprland, as summarised by search; full page text not fetched). Omarchy ships `xdg-desktop-portal-gtk` (section 8).
- **Ubuntu 26.04** offers `xdg-desktop-portal` 1.21.1, `xdg-desktop-portal-gtk` 1.15.3 and `zenity` 4.2.1 (`apt-cache policy`).

**Tauri dialog plugin.**
- 2.9.0. `pick_folder(cb)` and `blocking_pick_folder() -> Option<FilePath>` (plugin source `lib.rs`).
- Default feature `gtk3` (`rfd/gtk3`). Feature `xdg-portal` is optional (plugin `Cargo.toml`).
- Folder picking is not supported on mobile (https://v2.tauri.app/plugin/dialog/).

**In the page.**
- `showDirectoryPicker()`: experimental; Chrome 86+; Safari `version_added: false`; Firefox false (MDN browser-compat-data `api/Window.json`). It returns a `FileSystemDirectoryHandle` whose handle exposes only `kind` and `name` (https://developer.mozilla.org/en-US/docs/Web/API/FileSystemHandle). It also needs a secure context (https://developer.mozilla.org/en-US/docs/Web/API/Window/showDirectoryPicker).
- `<input webkitdirectory>`: Safari 11.1+. `webkitRelativePath` is "relative to the selected ancestor directory" (https://developer.mozilla.org/en-US/docs/Web/API/HTMLInputElement/webkitdirectory). No absolute path, and it enumerates every file of the folder.
- WebKitGTK's behaviour for these is **not confirmed** separately.

## 10. Single instance and the local server

**Short answer.** Use one of these:
- Tauri's plugin (D-Bus on Linux, a Unix socket on macOS).
- A lock file with `std::fs::File::try_lock` (stable since Rust 1.89).
- The fixed port itself.

For the server, bind `127.0.0.1:0` to get a free port and read it back with `local_addr()`. But a random port changes the page's origin every run (section 1). It also collides with nothing only if the existing `gmm serve` login agent isn't holding the watch.

**Facts.**
- **Tauri plugin:** when a second instance starts, the plugin hands its args and cwd to the first and exits. On Linux it "uses DBus" with service name `org.{id}.SingleInstance`, which Snap and Flatpak must declare (https://v2.tauri.app/plugin/single-instance/). On macOS it is a Unix socket in `/tmp` (plugin 2.5.5 `platform_impl/macos.rs`), and it needs `zbus` on Linux (plugin `Cargo.toml`). It "must be the first one to be registered".
- **Lock file:** `File::try_lock` "corresponds to the `flock` function on Unix with … `LOCK_EX` and `LOCK_NB`". The lock is released when the file is closed (https://doc.rust-lang.org/std/fs/struct.File.html). The second copy can then bring the first forward, e.g. by an HTTP call to the running server.
- **Fixed port:** a failed bind on 8377 is itself a single-instance signal. But it cannot tell another `gmm` from an unrelated program. Note that `packaging/setup.sh` can install `gmm serve` as a login item on 8377 (repo `packaging/README.txt`), so the app and the agent would contend for the port and for the watch (only one USB session at a time; `docs/product/architecture.md`).
- **Free port:** "Binding with a port number of 0 will request that the OS assigns a port … queried via the `TcpListener::local_addr` method" (https://doc.rust-lang.org/std/net/struct.TcpListener.html). tokio's `TcpListener` mirrors this. `src/guard.rs` already accepts `localhost` on loopback, so `http://localhost:<port>/` passes the guard.

## 11. Homebrew tap

**Short answer.**
- A tap is a GitHub repository named `homebrew-<x>`, with `Formula/` and `Casks/` folders.
- **The desktop app (`.app` in a dmg) is a cask.** It points at a public GitHub release asset, with `url`, `sha256`, `app` and `depends_on`.
- **`gmm serve` is a formula.** It is built from a tag tarball with `cargo install *std_cargo_args` and has a `service do` block, so `brew services start` replaces the hand-written LaunchAgent.
- Since Homebrew 6.0 every third-party tap must be trusted explicitly.
- `--no-quarantine` is gone.
- Homebrew is disabling un-Gatekeeper-able casks in its own tap.
- So the cask should ship a signed and notarised dmg.

**Tap layout and naming** (https://docs.brew.sh/How-to-Create-and-Maintain-a-Tap):
- "If hosted on GitHub, we recommend that the repository's name start with `homebrew-`", which allows the short `brew tap user/repo`.
- Formulae go in `Formula/` (or `HomebrewFormula/`, or the root), casks in `Casks/`, commands in `cmd/`.
- Install with `brew install user/repo/<name>`. Cask tokens must be globally unique, so prefixing with your GitHub user is suggested.
- `brew tap-new user/repo` "Generate[s] a new tap with GitHub Actions workflows for testing formulae and casks". `brew test-bot` "Tests the full lifecycle of a Homebrew change to a tap". `brew audit` checks "for Homebrew coding style violations", and `brew style` checks style conformance (`docs/Manpage.md` in Homebrew/brew, BSD-2-Clause).

**Formula vs cask.**
- A cask installs prebuilt artefacts such as an `app`. It "requires the identity and download stanzas" (`version`, `sha256`, `url`, `name`, `desc`, `homepage`) and at least one artifact. `depends_on arch:` and `depends_on macos:` are available.
- `zap` is required only "in `homebrew/cask`" and runs only on `uninstall --zap` (https://docs.brew.sh/Cask-Cookbook).
- **GitHub release URLs are normal.** Existing casks use them, e.g. `rectangle` with `url https://github.com/rxhanson/Rectangle/releases/download/v2.0.5/Rectangle2.0.5.dmg` and `depends_on macos >= 14` (https://formulae.brew.sh/api/cask/rectangle.json).
- **The download must be public.** The Cask Cookbook says hosts that block command-line clients "cannot be used in casks". A private release asset is not downloadable without credentials (inferred).

**Gatekeeper and quarantine, as of December 2026.**
- **Homebrew 5.0.0 (2025-11-12):** "Casks without codesigning are deprecated"; "`--no-quarantine` and `--quarantine` flags have been deprecated"; "We will disable all Homebrew/homebrew-cask casks that fail Gatekeeper checks in September 2026" (https://brew.sh/2025/11/12/homebrew-5.0.0).
- **Homebrew 6.0.0 (2026-06-11):** "Casks that fail macOS Gatekeeper checks … remain on track to be disabled in September 2026". It also "requires taps (and tap-qualified formulae and casks) to be explicitly trusted before their code is evaluated or run" (https://brew.sh/2026/06/11/homebrew-6.0.0/; https://docs.brew.sh/Tap-Trust).
- **Flag removal:** commit "Remove leftover code for `--no-quarantine`" on 2026-07-30 (https://github.com/Homebrew/brew/commit/ba25213c814e97221de92852643fd07c5df19e65). The current manpage has no quarantine flag. The exact release that removed the flag is **not confirmed**.
- **Third-party taps:** the September 2026 disabling is stated for Homebrew/homebrew-cask only. Acceptable Casks also covers only `homebrew/cask`: "apps … that Gatekeeper can assess must pass Homebrew's Gatekeeper checks" (https://docs.brew.sh/Acceptable-Casks).
- **Inferred consequences:** a third-party cask is not forced to pass Gatekeeper. But users can no longer skip quarantine through brew, so an un-notarised app would hit the Privacy & Security flow (section 5).
- **Current version:** Homebrew 7.0.0 came out on 2026-09-13; the latest is 7.0.21 (2026-12-11) (GitHub releases API). 7.0.0 notes: "Tap trust remains the primary protection against malicious third-party casks", and new services are named `sh.brew.<formula>` (https://brew.sh/2026/09/13/homebrew-7.0.0/).

**Formula details.**
- **Building from a tag tarball** of a public GitHub repository is the core pattern. Example: `ripgrep` uses `url "https://github.com/BurntSushi/ripgrep/archive/refs/tags/16.0.0.tar.gz"`, `depends_on "rust" => :build`, `system "cargo", "fetch", *std_cargo_fetch_args`, then `system "cargo", "install", *std_cargo_args` (https://github.com/Homebrew/homebrew-core/blob/main/Formula/r/ripgrep.rb).
- **No network in `install`:** Homebrew moves downloads to a fetch phase and the `install` step disables networking (https://brew.sh/2026/09/13/homebrew-7.0.0/; https://docs.brew.sh/Formula-Cookbook).
- **`service do`:** sets `run`, `keep_alive`, and `log_path` / `error_log_path` ("path to write `stdout`/`stderr` to"). No default log location is documented, so set e.g. `var/"log/gmm.log"` (https://docs.brew.sh/Formula-Cookbook).
- **`brew services`** "operate[s] on `~/Library/LaunchAgents` or `~/.config/systemd/user` (started at login)" without sudo (Homebrew `docs/Manpage.md`). It can replace `setup.sh`'s LaunchAgent on macOS and a systemd user unit on Linux.
- **ffmpeg:** `:optional`/`:recommended` dependencies are "not allowed in `Homebrew/homebrew-core`" but are not called deprecated, so a personal tap may use `depends_on "ffmpeg" => :recommended` (https://docs.brew.sh/Formula-Cookbook). A plain `depends_on "ffmpeg"` is the simple alternative.
- **Tests:** `test do` runs in a temporary `testpath`. "`foo --version` and `foo --help` are bad tests", though better than none.

**Linux.**
- Formulae work on Homebrew on Linux.
- Casks may target "macOS, Linux or both when Homebrew supports its artifact types" (https://docs.brew.sh/Acceptable-Casks). 6.0.0 "adds AppImage support for Linux".
- A dmg/`app` cask is macOS-only (inferred from the artifact type). The primary Linux route remains .deb / pacman.

## 12. Signing and notarising in practice

**Short answer.**
- Sign the `.app` (hardened runtime, timestamp) and the `.dmg`, both with **Developer ID Application**.
- Notarise the dmg (the outermost container) with `notarytool submit --wait`, then staple the dmg.
- On GitHub Actions, import the `.p12` into a temporary keychain from secrets.
- Over ssh on the home Mac, unlock a dedicated keychain in the same session, or `codesign` fails with `errSecInternalComponent`.
- Certificates from the current G2 Sub-CA expire **annually**.

**Certificates** (https://developer.apple.com/help/account/certificates/create-developer-id-certificates; https://developer.apple.com/support/developer-id/; https://developer.apple.com/news?id=w4atic4c):
- "Developer ID Application: A certificate used to sign a Mac app"; "Developer ID Installer: … to sign a Mac Installer Package". A dmg needs no Installer certificate.
- "**Required role:** Account Holder" (admins with the cloud-managed Developer ID role can use cloud-managed certificates). Limit: five of each type.
- **Validity (Apple news, 2026-10-01):** the original Developer ID Sub-CA "expires on February 1, 2027. Certificates issued by this authority will stop working on that date." The replacement G2 Sub-CA "is valid until 2031, but the certificates issued by the certificate authority expire annually and must be renewed each year." When creating the certificate, "select G2 Sub-CA".
- "Previously signed and notarized Mac software (with a secure timestamp) will keep working". Apps signed while the certificate was valid keep running after it expires, but updates need a new certificate.

**Signing and stapling order** (Apple DTS, "Packaging Mac Software for Distribution", https://developer.apple.com/forums/thread/701581, superseded by Apple's "Packaging Mac software for distribution" doc):
- Sign the dmg with `codesign -s "Developer ID Application: …" --timestamp -i <id> <dmg>`. "Sign your disk image with a code signing identity, not an installer signing identity."
- "If you're using nested containers, only notarize the outermost container".
- Staple with `xcrun stapler staple <dmg>`. "Stapling is recommended but not mandatory", but without it an offline Mac may block the app.
- Notarisation requires the hardened runtime, a secure timestamp and no `get-task-allow`. `notarytool` replaced `altool` (https://developer.apple.com/documentation/security/notarizing-macos-software-before-distribution).
- The notary service makes tickets for the disk image and each nested item. A ZIP cannot be stapled (https://developer.apple.com/documentation/security/customizing-the-notarization-workflow).
- Tauri's bundler signs the dmg when a real identity is set; it skips ad-hoc (tauri-bundler 2.11.1 `dmg/mod.rs`).

**(a) GitHub Actions on a macOS runner** (https://docs.github.com/en/actions/how-tos/deploy/deploy-to-third-party-platforms/sign-xcode-applications):
- **Secrets:** `BUILD_CERTIFICATE_BASE64`, `P12_PASSWORD`, `KEYCHAIN_PASSWORD`.
- **Steps:**
  1. `security create-keychain -p "$KEYCHAIN_PASSWORD" $KEYCHAIN_PATH`
  2. `security set-keychain-settings -lut 21600 $KEYCHAIN_PATH`
  3. `security unlock-keychain -p … $KEYCHAIN_PATH`
  4. `security import $CERTIFICATE_PATH -P "$P12_PASSWORD" -A -t cert -f pkcs12 -k $KEYCHAIN_PATH`
  5. `security set-key-partition-list -S apple-tool:,apple: -k "$KEYCHAIN_PASSWORD" $KEYCHAIN_PATH`
  6. `security list-keychain -d user -s $KEYCHAIN_PATH`
- **Cleanup:** hosted runners are destroyed after the job; self-hosted runners need `security delete-keychain` in an `always()` step.
- **Notarisation credentials:** either an App Store Connect API key or Apple ID + app-specific password + team ID. Tauri reads `APPLE_API_ISSUER`/`APPLE_API_KEY`/`APPLE_API_KEY_PATH`, or `APPLE_ID`/`APPLE_PASSWORD`/`APPLE_TEAM_ID` (https://v2.tauri.app/distribute/sign/macos/). App-specific passwords are needed because of 2FA (Apple notarization workflow doc above).
- **Public repository:**
  - "secrets are not passed to the runner when a workflow is triggered from a forked repository" (except `GITHUB_TOKEN`) (https://docs.github.com/en/actions/how-tos/write-workflows/choose-what-workflows-do/use-secrets).
  - Environments with required reviewers: "a job cannot access environment secrets until one of the required reviewers approves it". On Free/Pro/Team this is available for public repositories (https://docs.github.com/en/actions/reference/workflows-and-actions/deployments-and-environments).
  - Restrict the environment to tags (deployment branches and tags).

**(b) The home Mac over ssh.**
- Apple DTS (https://developer.apple.com/forums/thread/712005) explains the failure: "The system locked the keychain when you logged out of the GUI. Logging in via SSH does not unlock the keychain. When `codesign` tries to use your code signing identity, the system attempts to present the keychain unlock dialog. That fails because you're logged in via SSH … The system returns the `errSecInternalComponent` error".
- **Fix:** `security unlock-keychain` in the same ssh session. For a non-GUI context, import with `security import IDENTITY.p12 -T /usr/bin/codesign -P …` and `security set-key-partition-list -S "apple:" -l "<identity>"`. Keep certificate and key in the same keychain, and do not sign as root or under sudo.
- A dedicated keychain follows the same `security create-keychain` / `unlock-keychain` / `set-key-partition-list` steps as the GitHub doc above.
- **notarytool:** `xcrun notarytool store-credentials "<profile>" --apple-id … --team-id … --password …` stores a keychain profile. Then `xcrun notarytool submit <file> --keychain-profile "<profile>" --wait` (https://developer.apple.com/documentation/security/customizing-the-notarization-workflow). That profile also lives in a keychain, so it must be unlocked over ssh too (inferred).

**Keeping the build machine's paths out of the binary.**
- `rustc --remap-path-prefix FROM=TO` rewrites path prefixes textually; "the **last** matching one is applied". Remap both relative and absolute forms.
- Scopes (`--remap-path-scope`) cover `macro` (e.g. `file!()` in panics), `debuginfo`, `diagnostics` and `object`.
- Caveats: build-script-generated paths are not covered. On Apple, OSO entries need `-oso_prefix` (https://doc.rust-lang.org/rustc/remap-source-paths.html).
- Dependencies under `~/.cargo/registry` need their own mapping (inferred; not addressed by the page).
- Cargo's `trim-paths` profile option is **still unstable** (needs `-Z trim-paths`; tracking issue rust-lang/cargo#12137) (https://doc.rust-lang.org/cargo/reference/unstable.html).
- Practical stable route: `RUSTFLAGS="--remap-path-prefix=$HOME=~"` (or `[build] rustflags`). Then check with `strings` (inferred).

## 13. Using the name "Garmin"

_Reporting what the sources say; not legal advice._

**Short answer.**
- Garmin's own notices say its marks "may not be used without the express permission of Garmin".
- No Garmin document found grants third-party software permission to put "Garmin" in its own name.
- No document found defines "for Garmin devices" / "compatible with Garmin" wording for desktop software.
- Garmin's developer brand pages cover Connect IQ apps and API data attribution only.

**Garmin's statements.**
- **Trademark notice in a current manual** (v2, "November 2026"): "Garmin®, the Garmin logo, fēnix®, ANT+®, Approach®, Auto Lap®, Auto Pause®, Edge®, inReach®, Move IQ®, QuickFit®, TracBack®, Virtual Partner®, and Xero® are trademarks of Garmin Ltd. or its subsidiaries, registered in the USA and other countries." It also lists Body Battery™, Connect IQ™, Garmin Connect™, Garmin Connect+, Garmin Express™, Garmin Pay™, … Varia™, Vector™ … "These trademarks may not be used without the express permission of Garmin." (https://www8.garmin.com/manuals/webhelp/GUID-708A8F4D-9A78-49CF-9528-DE109BBCC472/EN-US/GUID-3197A9A1-B8DC-40D4-A073-4DFC6757A3E8.html)
- **tactix:** the tactix manual lists "tactix™" (with Garmin Connect™, BaseCamp™ …) as a trademark of Garmin Ltd. and repeats the permission sentence (https://www8.garmin.com/manuals/webhelp/tactix/EN-US/GUID-B5624E27-0D90-47E6-B0F3-34A059B9C74D.html). Other Garmin notices show tactix with ® (per search results; not opened).
- **Connect IQ brand guidelines:** "You cannot use any elements of Garmin branding in your icon without express permission from Garmin". The Connect IQ badge may be used "to promote apps that are compatible and available on the Connect IQ store". Do not alter brand images (https://developer.garmin.com/brand-guidelines/connect-iq). This applies to Connect IQ apps, not to desktop tools.
- **Garmin API Brand Guidelines (V 6.30.2025):**
  - They concern attribution of Garmin device-sourced data: "Garmin [device model]" next to data. Allowed examples include "This chart was created using data provided by Garmin devices"; "Not acceptable: Garmin speed model".
  - The tag logo must not be altered, animated or used "in avatars, badges or unrelated imagery".
  - When authenticating against an official Garmin app, "Do not abbreviate, truncate or stylize the Garmin app name".
  - Source: https://developer.garmin.com/downloads/brand/Garmin-Developer-API-Brand-Guidelines.pdf. This applies to API licensees; the project uses no Garmin API.
- **The Garmin delta:** no rule about the delta symbol was found in these documents. The Consumer Brand Style Guide, which they reference for logos, was not read (**not confirmed**).

**Platforms.**
- **GitHub trademark policy:** a violation is use "that may mislead or confuse others with regard to its brand or business affiliation".
  - With clear intent to mislead, GitHub suspends the account.
  - Otherwise the owner gets "an opportunity to clear up any potential confusion".
  - Usernames may be released to the trademark holder.
  - The page addresses accounts and usernames, not repository names (https://docs.github.com/en/site-policy/content-removal-policies/github-trademark-policy).
- **Homebrew:** no trademark rule was found on docs.brew.sh. Token rules: the token matches the file name, a clashing token gets the vendor prefix, and the more widely recognised app keeps the unprefixed token (https://docs.brew.sh/Cask-Cookbook; token reference not confirmed on docs.brew.sh).

## 14. Name collisions: Tonearm, Wristband, Wristreel

Checked on 2026-12-15:
- Homebrew via `formulae.brew.sh/api/{formula,cask}/<name>.json`
- crates.io API
- the Arch package search JSON
- the AUR RPC v5
- `apt-cache policy`/`apt-cache search` on Ubuntu 26.04
- one web search each

| Name | Homebrew formula/cask | crates.io | Arch / AUR | Ubuntu 26.04 | Web |
|---|---|---|---|---|---|
| **Tonearm** | none (404 / 404) | none | AUR **`tonearm` 1.5.1-1** and `tonearm-git`: "Unofficial native GTK4 / Adwaita music streaming client for TIDAL", GPL-3.0-or-later, https://codeberg.org/dergs/Tonearm | none | Flathub `dev.dergs.Tonearm` (https://flathub.org/apps/dev.dergs.Tonearm); covered by OMG! Ubuntu, Jan 2026 (https://www.omgubuntu.co.uk/2026/01/tonearm-tidal-client-for-linux-beta) |
| **Wristband** | none | **`wristband` 0.1.4** (updated 2026-07-11): "Consent-gated, domain-scoped reader for the user's own br…" (https://crates.io/crates/wristband) | none | none | a generic product word: many "smart wristband" apps and music wristbands (e.g. https://apps.apple.com/us/app/id1085523388) |
| **Wristreel** | none | none | none | none | no product or company of that name; results were wrist rollers and fishing reel straps |

**Verdict.**
- **Wristreel looks free** in every channel checked.
- **Tonearm clashes** directly: a music app on Linux, in the AUR under that exact name, and on Flathub.
- **Wristband** is taken on crates.io and is too generic to search for or to own.

A trademark-register search (USPTO/EUIPO) was not done (**not confirmed**).

## Not confirmed / open

- Whether WKWebView on macOS 14+ blocks `http://127.0.0.1:<port>` without `NSAllowsLocalNetworking`. Apple's text covers ATS in general (and says IP addresses are blocked by default), not loopback in web views specifically. A test on a real Mac is needed. Using `localhost` plus the key avoids the question.
- Apple's own wording for what a fully **unsigned** arm64 app shows ("damaged" vs "can't be verified"). Only Tauri's docs say "broken".
- Whether a non-sandboxed, hardened-runtime app needs any entitlement for IOKit USB access (as `nusb` does). The docs imply no, but no statement says so.
- The exact Apple primary source for "the linker ad-hoc signs arm64 output". It was seen only via a secondary copy of the Big Sur release note.
- Whether `tauri build` works with no `frontendDist` at all, when the window is created in Rust with an external URL.
- Build time and binary size for either candidate: no documented numbers beyond the AppImage range.
- Which Arch package ships `WebKitWebDriver` (the Arch file list was not read).
- Whether `webkit2gtk-4.1` is preinstalled on a fresh Omarchy.
- The Arch wiki (WebKitGTK, PKGBUILD/Rust guidelines) refused automated reads, so it was not used.
- libsoup 3's licence at its own project page (not checked).
- An end-of-life date for the WebKitGTK 4.1 (GTK 3) API: none found.
- Tauri 3 stable release date: not announced in the sources read.
- The full text of the Hyprland wiki page on the portal: only the search summary was read.
- Whether `tauri-driver` / `WebKitWebDriver` can drive a plain wry app on Linux. wry exposes the automation flag, but no documented harness exists.
- Homebrew: which release actually removed `--no-quarantine`. The leftover code went on 2026-07-30; the current manpage has no flag.
- Homebrew: whether any Gatekeeper rule is enforced for casks in **third-party** taps. Only homebrew/cask is named.
- Apple: Developer ID certificate validity is now one year for G2 certificates (Apple news 2026-10-01). The validity period is not stated on the certificate help page itself.
- Garmin: no document found on compatibility wording ("for Garmin", "compatible with Garmin") for non-Connect-IQ software, nor on the delta logo (the Consumer Brand Style Guide was not read).
- Names: no trademark-register search was done for Tonearm, Wristband or Wristreel.
