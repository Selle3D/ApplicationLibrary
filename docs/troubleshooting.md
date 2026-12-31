# Troubleshooting

## The program does not start

**Smart App Control** blocks programs that are not signed and not yet well known. The MSI installs,
slowly and without an error, but the window never opens, and `applib` answers that a policy has
blocked the file.

See *Windows Security > App & browser control > Smart App Control*. While it is on, Application
Library cannot be used on that computer until it is signed. Turning Smart App Control off lowers
the protection for the whole computer, not only for this program, so think it through first, and ask
whoever looks after the computer if that is not you.

A company's own App Control or AppLocker rules can block it in the same way. Whoever manages them can
allow the program.

## Needs internet

![A Chocolatey package marked Needs internet, with the reason](images/needs-internet.png)

The package is in the library, but not everything it needs is, so installing it takes an internet
connection. The application's page gives the reason. It is most often one of these:

| Reason | Meaning |
|---|---|
| the install script works out an address as it runs | The address cannot be read without running the script, which Application Library never does |
| … has only a weak checksum, or no checksum stated plainly | The installer could not be checked, so it was not kept |
| … is not an https address | The download is not protected on its way, so it was not kept |

See if the same application is in winget: there the installer itself is always downloaded.

## A checksum is wrong

**When downloading:** *the file the publisher offers … is not the one its WinGet manifest describes*.
The publisher has replaced the file and winget's description is not updated yet. The file is not kept.
Try again in a day or so, or choose another version. If it goes on, report it to the
[winget-pkgs](https://github.com/microsoft/winget-pkgs/issues) project.

**When checking the library:** *has changed: its SHA-256 is not the one recorded*, or *is missing*.
Someone or something has changed the file since it was downloaded. Do not install it.

1. Delete the folder of that version, such as `Igor Pavlov\7-Zip\26.05`. If you keep more than one kind
   of installer, delete only the one inside it, such as `winget-x64-msi-machine`.
2. Download the version again: on the application's page with **Show other versions**, or with
   `applib download 7zip.7zip --version 26.05`.
3. Run **Check all files** again.

## The library cannot be opened

| Message | What to do |
|---|---|
| … cannot be reached | Check that the server answers and that you are connected to the network or VPN |
| … is not a library | The folder has no `.applib`. Choose the right folder, or make a library with `applib init <folder>` |
| … was made by a newer version of Application Library | Install the latest release |
| Access is denied | You may read the library but not change it; see [A shared library](shared-library.md#set-it-up) |

## Some records in the library could not be read

*Library* lists the files and folders it could not read, and the rest works as usual.

- **Access is denied:** ask whoever looks after the share for the right to read that folder. Do not
  delete it.
- **A `media.json` that does not read:** the record of that version is damaged. Move the folder it lies
  in away and download the version again.

## The source does not answer

- **… was not found in the source:** check the id. winget tells upper and lower case apart, so it is
  `7zip.7zip` and not `7ZIP.7zip`.
- **The Chocolatey community feed is limiting this network:** too many packages were downloaded from
  your network in a short time. Wait an hour.
- **winget could not be started, or fails:** run `winget search 7zip` in a terminal. If that fails too,
  update *App Installer*. The SYSTEM account does not have winget.

## Could not be checked

The security check could not say anything about the version. It does not mean that it has flaws, nor
that it has none. The application's page gives the reason:

- **It is not clear which product in NVD it is:** click **Change** and tick the right product.
- **NVD has no product of this name:** there is nothing to tick. Click **Change** and type the product
  under *Another, as vendor:product*, or choose *Not in NVD* if NVD does not have it. See
  [Which product it is](security-flaws.md#which-product-it-is).
- **NVD has no reports of …:** a product was chosen by hand, and NVD has nothing about one of that name.
  See if it is spelled as in NVD. If it is, nobody has reported a flaw in it, but the program cannot tell
  that from a misspelling and so does not say *None known*.
- **Somebody chose that NVD does not have it:** *Not in NVD* was chosen for the application. It stays at
  *Could not be checked* unless a flaw is found in another way, as there is no product in NVD to go by. Nothing
  more needs to be done. If NVD has it after all, click **Change** and tick or type the right product, or
  click **Match automatically**.
- **NVD:**, **OSV:** or **CISA:** and then an error, such as *NVD: http status: 503*: that service did not
  answer. Check again later. NVD limits how much is asked, and a [free key](security-flaws.md#how-long-it-takes) helps. A firewall must let through
  `services.nvd.nist.gov`, `api.osv.dev` and `www.cisa.gov`.

## Proxy

Chocolatey, icons and other direct downloads use the proxy that Windows is set to use, including an
automatic configuration script. The environment variables `HTTPS_PROXY` and `NO_PROXY` come first when
they are set. Certificates are checked against the Windows certificate store, so a company certificate
installed there is trusted.

winget makes its own connections and has its own proxy setting; see
[Microsoft's documentation](https://learn.microsoft.com/windows/package-manager/winget/settings).

## Still stuck?

Search the [issues](https://github.com/Selle3D/ApplicationLibrary/issues) or open a new one with the
version (`applib --version`), what you did and the whole message. Leave out server names and user names.
A security problem is reported privately instead; see the [security policy](../SECURITY.md).
