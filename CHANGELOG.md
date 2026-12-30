# Changelog

All notable changes to Application Library are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [0.1.0] - 2026-12-30

The first version.

### Added

- A library of installers on a folder or file share that several people can use, from winget and
  the Chocolatey community feed, with what each application needs first.
- A scan for newer versions. It only tells; you choose what is downloaded, and older versions stay.
- SHA-256 or SHA-512 checks of what is downloaded, and `applib verify` for what is in the library.
- A window with the library, the updates, a search of both sources and the progress of downloads,
  and the command line `applib`.
- An optional connection to adtwrap, which makes a package of a version in the library.
