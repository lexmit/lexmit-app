# lexmit-app

A desktop editor for translators working on projects pinned to Lexmit 0.3.0, 0.4.0 or 0.5.0. It is an early prototype: it is developed and tested on Linux, and the Windows and macOS test packages are experimental. The Windows one is not yet tested on Windows. Add a public project or open a trusted local folder, choose a language, and work through its translations. Saving changes the selected language's locale file.

## Run the prototype

Use Rust and Cargo, Bun 1.5.0, Git, OpenSSL, curl, tar, and a Linux desktop with X11 or XWayland and a Vulkan-capable driver. The build has been tested on Arch Linux. On macOS 13 or later, install Apple's command line tools with `xcode-select --install` instead of the Linux desktop. Keep the build directory and sidecar together in this checkout.

```sh
bun install
cargo run
```

`bun install` verifies the npm archives against `sidecar/engines.json`, compiles the supported Lexmit versions into one executable and prepares the runtime for the interface translations. It copies the host's Git on Linux, and downloads and verifies MinGit on Windows and the Git that GitHub Desktop ships on macOS. Run it again after changing the sidecar. Unchanged builds reuse the local files.

To supply local Lexmit archives, run `bun sidecar/build.mts <0.3.0.tgz> <0.4.0.tgz> <0.5.0.tgz>` in manifest order. Native builds use Bun’s ahead-of-time compiler and trim unused runtime APIs. Builds for another system or processor use Bun’s JIT runtime. Cargo gets GPUI from the locked crates.io dependencies.

The project library opens on launch and shows which languages still have missing translations or reviews. Click a row to open it. Choose **Add project...** › **From a link...** and paste a public project's HTTPS link to download it with its full history. The app also accepts GitHub links copied from a file or branch page and links that start with `github.com/`. A link to a project already in your library opens that project. **Remove from library** keeps downloaded files and translation work on disk. Adding the link again reuses that download. Each language has its own working copy under the app's data folder.

The app also looks for Lexmit checkouts in your home folder and the folders directly inside it. On macOS it skips Desktop, Documents, Downloads, Library, Movies, Music and Pictures, because macOS asks for permission before an app can look there. To open another checkout, choose **Add project...** › **From a folder on this computer...** or press **Ctrl+O**. The first time you open your own folder, the app asks how it should use it. **Keep my folder as it is** uses a separate working copy under the app's data folder and leaves your branch, files and unsaved changes untouched. **Use my folder directly** saves into your folder on the branch you have checked out. The row menu can change the choice, point a local project at another folder, or remove the project from the library. A removed folder stays hidden until you add it again. The library names projects after their origin or their local folder and keeps the folder choices and last-opened languages in `lexmit-app/projects.json` in your configuration folder (`$XDG_CONFIG_HOME` or `~/.config` on Linux, `%APPDATA%` on Windows, `~/Library/Application Support` on macOS). A project you open for the first time starts in the interface language if it has one, otherwise in the language with the most work. You can also pass a checkout and an optional target language on launch.

```sh
cargo run --locked -p lexmit-app -- path/to/checkout it
```

The selected root must contain a regular `lexmit.config.json`. At least one tracked `package.json` in the current Git commit must pin `@shulha/lexmit` to exactly `0.3.0` or `0.4.0`, or `@lexmit/lexmit` to exactly `0.5.0`. Lexmit was renamed in 0.5.0, and a pin must use the name its version was published under. All declarations in dependencies and devDependencies must agree. The app runs that exact version for editing and recording. A project whose engine is unavailable stays in the library, with a message explaining why it cannot open. Use trusted local checkouts, including their working trees and Git metadata.

Each language opens on **All**, a grid of every key with its English beside the translation, sorted by key. **Missing** rows need a translation. **Review** rows are translations whose English changed since they were accepted. A Review row shows removed and added words beside the stored translation. **Keep translation** accepts the text for the new English, and editing it turns the action into **Save & next**. On projects pinned to 0.4.0 or later, All also lists **Accepted** translations, which you can correct. **To do** shows only the work, Review first, and **Missing**, **Review** and **Accepted** narrow the grid to one kind. In Review and Accepted, **Other form** opens the matching singular or plural row in All. Projects on 0.3.0 list Missing and Review only.

On 0.4.0 and later, some Review rows offer **Prepare for review** first. It updates the selected language, records the review changes separately and refreshes the list so you can keep the translation. Record any saved translations for that language before preparing it. On 0.3.0 projects, ask a maintainer to prepare these rows.

A language opens on its list from the top, with no row open. Click a row to open it. With the list focused, press **Enter** or **Alt+Down** for the first row and **Alt+Up** for the last. Press **Esc** or click the row’s close button to return to the list and keep your draft. Press **Ctrl+F** to search by English wording, key or stored translation. **Enter** moves from search into the open row's field, or opens the first match. Missing entries that need both forms of a pair show both fields together. **Ctrl+Enter** keeps or saves through Lexmit and advances within the filtered rows. **Alt+Up** and **Alt+Down** move between rows, and **Skip** retains the unfinished text. On macOS, use **Command** instead of Ctrl and **Option** instead of Alt.

**Projects** returns to the library. Drafts and searches survive project and language switches during the current run. Drag the right edge of the language sidebar to resize it. The app remembers your width across restarts. Double-click the edge to restore automatic sizing, or use the title bar button to hide the sidebar. When the sidebar is hidden or the window is narrow, switch languages in the title bar. The app asks before discarding unfinished work on close. **Save & next** writes through Lexmit. The language panel shows how many saved entries are waiting. Choose **Record translations** to add that language's saved file to local history and refresh its counts. The first time, enter the name and GitHub-linked email or private GitHub address you want credited. Change them any time under **Translator credit** in the title bar. The app keeps your credit details and the record of saved work across restarts.

Downloaded projects and **Keep my folder as it is** give each language a separate working copy under the app's data folder, sharing the project's existing Git history. **Use my folder directly** records on the branch you already have checked out. Only the selected language's file is included. Recording runs Lexmit's staged check and stays on this device. Submission is still a separate step.

## Optional GitHub sign-in

Choose the GitHub icon in the title bar, then **Sign in with GitHub**. Enter the code at [github.com/login/device](https://github.com/login/device) in your browser. Lexmit reads your public profile and requests session renewal. You can translate and record work offline.

After signing in, select your avatar in the title bar, then select your username to open your GitHub profile in the browser.

To use your account for future translations, choose **Translator credit** → **Use GitHub details**. Check the username and suggested GitHub noreply address before saving. If your account uses an older address, you can edit it to match [your GitHub email settings](https://github.com/settings/emails).

The app stores the session in your system credential manager and reconnects on launch. On Linux, sign-in requires a working Secret Service. **Sign out** removes the local session and keeps your work and saved credit details. To revoke access on GitHub, visit [Authorized OAuth Apps](https://github.com/settings/applications).

## Translate the app

The interface language is independent of the project language being edited, and is chosen from the menu at the end of the title bar. The interface strings live in `locales/`, and a language appears in the menu once it has at least one translation.

<!-- TRANSLATION_STATUS_START -->

<div align="center">

<!-- prettier-ignore -->
| Language | Translation | Contributors |
| --- | --- | --- |
| [English (en)](locales/en.json) | <img src="assets/i18n/status/en.svg" alt="English source: 170 valid strings."> Complete | - |
| [Русский (ru)](locales/ru.json) | <img src="assets/i18n/status/ru.svg" alt="Русский (ru): 170 accepted, 0 review, 0 missing; Complete."> Complete | [ShulhaOleh](https://github.com/ShulhaOleh) |

<div class="i18n-status-legend"><img src="assets/i18n/status/legend/accepted.svg" alt=""> Accepted <img src="assets/i18n/status/legend/review.svg" alt=""> Review <img src="assets/i18n/status/legend/missing.svg" alt=""> Missing</div>

</div>

To improve an existing language or add a new one, follow the
[translation guide](locales/README.md).

<!-- TRANSLATION_STATUS_END -->

### Parity with the Lexmit CLI

An ignored test checks that the app writes the same bytes as `lexmit translate`. It clones a full-history [Modrex](https://github.com/modrexio/modrex) checkout twice at one commit, saves the same Italian entry and singular/plural pair through the app's session and sidecar and through the npm Lexmit CLI of the version that checkout pins, then compares `it.json` and runs `lexmit check` and `lexmit verify` in both clones. Set `LEXMIT_PARITY_APP_CHECKOUT` to a clone saved by hand in the window to compare that instead. The text to type is at the top of the test.

```sh
npm install --prefix /tmp/lexmit-cli @lexmit/lexmit@0.5.0
LEXMIT_PARITY_REPO=/absolute/path/to/modrex \
LEXMIT_PARITY_CLI=/tmp/lexmit-cli/node_modules/@lexmit/lexmit/dist/cli.mjs \
cargo test -p lexmit-session --test parity -- --ignored --nocapture
```

### Windows test package

`sh scripts/package-windows.sh` builds `target/lexmit-app-windows-x64.zip` on Arch Linux. It includes the app, the sidecar with every bundled Lexmit version, MinGit, a disposable Review fixture and the test steps in `scripts/windows/TESTING.txt`. It downloads Rust's Windows target into an isolated rustup under `target/` and MinGW-w64 from Arch's signed packages, checks MinGit and the MinGW-w64 packages against a pinned digest or signature, and checks the rustup installer against the checksum published beside it. GPUI's Windows renderer needs fxc.exe to precompile its shaders, which only runs on Windows, so `vendor/gpui_renderer_d3d11` is patched to compile them from embedded source at startup. Windows and macOS builds bundle Noto Serif (`crates/desktop/fonts`, SIL OFL 1.1).

### macOS test package

`sh scripts/package-macos.sh` builds `target/lexmit-app-macos-arm64.zip` on an Apple Silicon Mac and `target/lexmit-app-macos-x64.zip` on an Intel one. Pass `arm64` or `x64` to build for the other processor. That package is larger and uses a Bun runtime without a pinned digest, so build releases on a matching Mac. The package holds `Lexmit.app` with the sidecar and Git inside, a disposable Review fixture and the test steps in `scripts/macos/TESTING.txt`. It needs macOS 13 or later. Rust goes into an isolated rustup under `target/`, and Git is checked against a pinned digest. The app is not signed with an Apple developer account, so macOS blocks a downloaded copy until you allow it in System Settings.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) for setup, the checks CI runs and how to write release notes, and [SECURITY.md](SECURITY.md) to report a security issue. Changes are listed in [CHANGELOG.md](CHANGELOG.md).
