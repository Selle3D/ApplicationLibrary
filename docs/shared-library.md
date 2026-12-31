# A shared library

Several people can use one library on a file share. There is no server and no database: everything
is in the folder.

## Set it up

1. Make a folder on the share, such as `\\server\share\Installers`.
2. Give those who add and update applications the right **Modify** on it.
3. Give those who only look and fetch files the right **Read**.
4. Everyone installs Application Library and chooses the same folder.

With only Read you can see the library, the last scan and security check, and the files. Scanning,
checking for security flaws, downloading and removing end with *Access is denied*, in the language of
your Windows.

## Working at the same time

- A new version is copied to the share under a temporary name, checked against its SHA-256 and then
  given its real name. Nobody sees half a version.
- If two people download the same version at once, the first one is kept.
- What one person adds or scans is seen by the others. Settings, such as the theme and which sources
  are searched, are your own.
- **Removing an application applies to everyone.** The files stay in the folder.

## Who did what

The library records who downloaded each version and who made the last scan and the last security
check, as user name and computer name, such as *anna on PC-01*. Everyone who can read the folder
can see it. The [privacy policy](../PRIVACY.md) tells what else is stored and sent.

## Look after the files

- Change nothing inside the version folders. If you want to keep notes or scripts with an
  application, put them somewhere else.
- **Settings > Check all files**, or `applib verify`, compares every file with the SHA-256 recorded
  when it was downloaded.

  ![Settings, with the library folder, the button Check all files and the switch for security flaws](images/settings.png)

- To free space, delete the folder of a version you no longer need. A scan offers the newest version
  again if you delete that one.
- Back up the whole folder, including `.applib`: it holds the list of applications
  that are kept up to date.

Next: [Troubleshooting](troubleshooting.md)
