# Getting started

## What you need

- 64-bit Windows with WebView2, which Windows 11 has.
- winget (*App Installer*), for applications from winget. Chocolatey need not be installed.
- A folder for the installers, on the computer or on a file share.

The programs are not signed yet. If Smart App Control is on, Windows blocks them; see
[Troubleshooting](troubleshooting.md#the-program-does-not-start) before you install.

## 1. Install

Download the MSI from the
[latest release](https://github.com/Selle3D/ApplicationLibrary/releases/latest), run it and start
*Application Library* from the Start menu.

## 2. Choose a folder

![The first start, with the button Choose folder](images/start.png)

Click **Choose folder**. An empty folder becomes a new library. If a colleague already has a
library on a file share, choose that same folder and you see what is in it.

## 3. Add an application

1. Type a name in the field at the top (Ctrl+K takes you there) and press Enter. winget and
   Chocolatey are searched at the same time.
2. Click the application you want.
3. Choose the version, architecture and type, or leave them as they are: you then get the newest
   version for this computer's architecture, as an MSI when there is one.
4. Click **Download and add**.

![Search results for vlc, with the choices for the picked application](images/search.png)

**Download what it needs too** also fetches what must be installed first, such as a Visual C++
runtime. Nothing is installed on your computer, and Chocolatey's scripts are never run.

The architecture, type and scope you pick are kept for later versions. To keep, say, both the x64
and the arm64 installer, find the application again, click **Add another kind** and pick the other one.

## 4. Look at what you have

![The library with six applications](images/library.png)

*Library* lists everything with its newest version, size and status. Click an application to see
its versions and what is known of them: silent switches, product codes, return codes and links.
**Open folder** shows the files.

![The page for 7-Zip, with two versions and one that can be downloaded](images/application.png)

**Show other versions** downloads an older version. **Remove from library…**, at the bottom of the
page, stops keeping the application up to date for everyone who uses the library; its files stay in
the folder.

## From the command line

The MSI also installs `applib.exe`, in the same folder as the window. That folder is not in `PATH`,
so go there first:

```powershell
cd "$env:ProgramFiles\Application Library"
.\applib init D:\Installers
.\applib search 7zip
.\applib add 7zip.7zip --arch x64 --type msi
.\applib add keepass --source choco
.\applib list
```

`.\applib --help` lists every command, and `.\applib add --help` the choices for one.

Next: [Updates](updates.md)
