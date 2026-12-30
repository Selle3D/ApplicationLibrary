# Reporting a security problem

Please do not open a public issue for a security problem. Report it privately on GitHub:
the repository's **Security** tab → **Report a vulnerability**.

Say which version of Application Library you use, what an attacker needs (for example write
access to the library folder) and what they gain, and how to reproduce it. A small package or
manifest that shows the problem helps. Leave out passwords and anything of your company's.

Application Library is looked after by one person in their spare time. You can expect an answer
within a week or two, and to be told when a fix is released. Fixes are listed in
[CHANGELOG.md](CHANGELOG.md).

## Supported versions

Only the latest release gets fixes.

## What counts

- Code that runs on the user's computer because of a crafted manifest, Chocolatey package,
  installer, icon or library folder. A Chocolatey script is read and never run.
- An installer that is kept although it does not match its checksum.
- A file written outside the library folder.

Someone who may write to the library folder can replace the installers in it, and the checksums
beside them; that is by design. Limit who may write there.
