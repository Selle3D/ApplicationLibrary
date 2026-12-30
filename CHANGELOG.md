# Changelog

All notable changes to Application Library are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [0.2.1] - 2026-12-30

### Fixed

- A version with a letter, such as OpenSSL 1.1.1k, counts as later than the one without, in the
  security check and in scans.
- The security check no longer says *None known* when NVD has no reports of the product chosen by hand,
  or when a report names only the version of a part of the program.
- A security check that gets no answer keeps the flaws found before. It no longer undoes a product
  somebody else chose while it ran, nor forgets an application whose record cannot be read.
- A report about another program that only names this one, such as *QAT Engine for OpenSSL*, no longer
  counts as a known flaw. When that is unclear it is shown as one that may apply.
- *OBS Studio* and the like are no longer taken for a product named by their last word alone.
- Long answers from NVD get up to 15 minutes on a slow connection, instead of one.
- An application NVD does not have is not asked for again within 20 hours, and when only CISA did not
  answer, only CISA is asked again.

## [0.2.0] - 2026-12-30

### Added

- A check for publicly reported security flaws in the versions in the library, against NVD, OSV and
  CISA's list of exploited flaws, in the window and as `applib vulnerabilities`. It is off until it is
  turned on in *Settings > Security*.

### Changed

- A right click offers only what is of use in the window: refresh, and editing of text.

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
