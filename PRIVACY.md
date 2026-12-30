# Privacy policy

Application Library has no telemetry, no advertising and no update check of itself. Nothing is
sent to its author. It will not transfer any information to other networked systems unless
specifically requested by the user or the person installing or operating it.

These are the connections it makes, and what starts them:

| When you | it contacts | and sends |
| --- | --- | --- |
| search | WinGet's source, through Microsoft's own `winget.exe`, and `community.chocolatey.org`, as chosen in the settings | the search text |
| look at search results, add an application or scan | `cdn.winget.microsoft.com` and the addresses that the WinGet manifest or the Chocolatey package names for icons | the package id, and a request for the picture |
| scan for newer versions | WinGet's source and `community.chocolatey.org` | the ids of the applications in the library |
| download | WinGet's source, `community.chocolatey.org` and its download servers, and the publisher's server that the package names | the package id and version |
| use a library on a file share | that share | the installers and the records below |
| open a link in an application's page | your browser opens it | |

Every server also sees your IP address, as with any connection, and Application Library's name and
version where it connects by itself. A proxy set in Windows is used.

## What is kept

- **In the library folder**, for everyone who can read it: the installers, where they came from,
  and your Windows user name and computer name with the time, for each download and for the last
  scan.
- **On your computer:** settings in `%APPDATA%\ApplicationLibrary`, unfinished downloads in
  `%LOCALAPPDATA%\ApplicationLibrary`, and the window's own data in
  `%LOCALAPPDATA%\se.selle3d.applicationlibrary`. Uninstalling leaves these; delete the folders to
  remove them.

## Other programs

- WinGet is Microsoft's, and its use is covered by the
  [Microsoft privacy statement](https://privacy.microsoft.com/privacystatement). So is the
  Microsoft Edge WebView2 runtime, which draws the window. Application Library loads no web page
  into it.
- The Chocolatey community feed has its [own privacy policy](https://chocolatey.org/privacy).
- With the connection to adtwrap turned on, Application Library starts the `adtwrap.exe` you
  chose, on your computer. It has a privacy policy of its own.
