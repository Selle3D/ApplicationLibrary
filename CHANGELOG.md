# Changelog

All notable changes to Application Library are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [0.2.2] - 2027-01-01

### Fixed

- One folder that cannot be read no longer keeps the whole library from opening, or the file check
  or the security check from finishing.
- A scan says in the window when applications could not be scanned, and `applib scan` ends with 1 when
  a record in the library cannot be read.
- An older version is no longer offered as an update when the newest one kept has been withdrawn.
- When a publisher has begun to number versions anew, such as from 2019.1 to 5.0, the newest version in
  the library is no longer taken to be the one with the highest number once a scan has been made. Nor
  is one with the old numbers pointed out as a newer version without known flaws.
- A version whose record is damaged is told as such, not offered as an update over and over.
- Downloading a version again, this time with what it needs, adds that to the version in the library.
  When a version was there already, what is told is what is there.
- What an application needs is listed, and added to an adtwrap package, in the order it must be
  installed in. This holds for versions downloaded from now on.
- The 32-bit installer of a Chocolatey package is kept also when it has the same name as the 64-bit one.
- An older version of a Chocolatey package that another needs is found among all its versions, not only
  the 40 newest.
- Frameworks in a zip are added to the adtwrap package of an MSIX for any architecture.
- An application is no longer added when its files could not be copied to the library.
- An application with the same names as one removed before gets a folder of its own.
- `applib download` goes on with the other kinds of an application when one fails.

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
