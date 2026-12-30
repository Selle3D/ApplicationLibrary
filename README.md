# Application Library

A Windows desktop app (and command line) that downloads installers from winget and Chocolatey
into a library on a shared folder, scans for newer versions and, if you turn it on, checks the
library for publicly reported security flaws. Nothing is installed on the computer: the files are
kept for packaging and deployment.

![The library, with the newest version, size and status of each application](docs/images/library.png)

## Quick start

Install the MSI from the [latest release](https://github.com/Selle3D/ApplicationLibrary/releases/latest),
start *Application Library* and choose a folder. Several people can use the same folder on a file
share. Type the name of an application at the top, press Enter and download it. **Scan now** then
tells when a newer version is out.

The [guide](docs/README.md) has the rest:
[getting started](docs/getting-started.md), [updates](docs/updates.md), also on a schedule,
[known security flaws](docs/security-flaws.md), [a shared library](docs/shared-library.md) and [troubleshooting](docs/troubleshooting.md).

The same from the command line, with `applib.exe` from the program's folder:

```powershell
applib init \\server\share\Library
applib add 7zip.7zip --arch x64 --type msi
applib add zoom --source choco
applib scan
applib download --all-updates
```

`--library <folder>` uses another library than the one chosen.

## The library

```text
<library>\Igor Pavlov\7-Zip\26.06\winget-x64-msi-machine\
    7z2606-x64.msi
    manifest.yaml      winget's own manifest
    media.json         where the files came from, their SHA-256, who downloaded them and when
    Dependencies\      what the application needs to be installed first
<library>\.applib\     what is kept up to date, the last scan and the last security check
```

- Older versions stay. A scan only tells; you choose what is downloaded.
- A variant (source, architecture, type, scope) stays the same. If a new version is not out as
  the MSI you keep, the scan says so and never takes an EXE instead.
- A version's folder appears whole or not at all, also when two people download it at once.
- To mend a damaged version, delete its folder and download it again.

## Sources

**Icons** come from the address the winget manifest or the Chocolatey package names, or else from the
installer itself, and are kept in `.applib\icons`. A scan finds those of applications that have none
yet. One without an icon is shown with its initials. Search results get theirs from the same addresses;
for winget the manifest is found through the index winget keeps on this computer.

**How far a download has come** is shown with its size. winget tells that only to a console, so it runs in
one that is not seen; should that fail, the download goes on without it.

**winget** downloads run one at a time for each user, also when the window and `applib` are used
together: two winget downloads of the same version disturb each other.

**winget** checks every installer's SHA-256 against its manifest. When a publisher replaces a file
before the manifest is updated, the download is refused; try again later.

**Chocolatey** need not be installed. The package, its dependencies and the installers its script
names are downloaded; the script is read and never run. An installer is kept only when the script
states an https address and a SHA-256 or SHA-512 that matches. Otherwise the version is marked
*Needs internet*, with the reason. The package's own script still points at the publisher's address,
so `choco install` does not use the installer kept beside it. The community feed blocks a network
that downloads more than about 20 packages a minute, so packages are fetched four seconds apart.

**Microsoft Store** is not supported: `winget download` requires a Microsoft Entra ID sign-in for
Store apps, even without the offline licence.

## Security flaws

*Settings > Security* turns on a check of the versions in the library against publicly reported flaws,
from NVD, OSV and CISA. It is off by default, and tells those services which applications are in the
library when it is used. See [known security flaws](docs/security-flaws.md).

## adtwrap

*Settings > Integrations* can connect to [adtwrap](https://github.com/Selle3D/adtwrap), a separate
program. It is off by default and nothing else depends on it. When it is on, a version gets the
button *Create adtwrap package*, and `applib adtwrap <id>` does the same. The package goes to the
company that is active in adtwrap.

What the application needs first, such as a Visual C++ runtime, is added to the package with
`adtwrap prerequisite add`, which installs it only where it is missing. adtwrap takes an EXE or an
MSI, and for an MSIX application the `.appx` or `.msix` of the frameworks it needs, which are
taken out of a zip when WinGet delivers them in one. The frameworks need adtwrap
0.8.0 or later; an older one refuses them, and that is told. Anything else the application needs is listed after the package is made, with the reason, as
is what adtwrap leaves to you, such as the silent arguments of an installer it does not know.

## Building

Needs Rust, WebView2 and the pinned `trunk`, `tauri-cli` and `wasm-bindgen-cli`, which
`tools\Get-BuildTools.ps1` fetches and checks.

```powershell
cargo test --workspace
.\tools\Get-BuildTools.ps1 -OutputPath C:\build-tools
$env:PATH = "C:\build-tools;$env:PATH"
.\tools\build.ps1        # the MSI and its SHA-256, in release\
```

A version tag such as `v0.1.0` makes the same build on GitHub (`.github\workflows\release.yml`) and
keeps the files with that run; publishing them is done by hand.

| Folder | What |
|---|---|
| `crates/applib-types` | What the library is made of, shared with the window's front end |
| `crates/applib-core` | The library on disk |
| `crates/applib-icons` | The icon in an installer |
| `crates/applib-sources` | winget and Chocolatey, and the reports of security flaws |
| `crates/applib-app` | Add, download, scan, verify, adtwrap |
| `crates/applib-cli` | `applib.exe` |
| `apps/applib-gui` | The window (Tauri and Leptos) |

## Code signing policy

The programs are not signed yet, so Smart App Control may block them. See the
[code signing policy](CODE-SIGNING.md) for how signing will be done and who approves it.

- [Privacy policy](PRIVACY.md): what Application Library sends, and to whom.
- [Reporting a security problem](SECURITY.md)
- [Changelog](CHANGELOG.md)

## License

GNU General Public License v3.0 only; see [LICENSE](LICENSE). The MSI includes
`THIRD-PARTY-NOTICES.txt`, with the licences of the libraries in Application Library.
