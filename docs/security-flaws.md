# Known security flaws

Application Library can tell whether a version in the library has security flaws that have been
publicly reported. It is off until you turn it on, for yourself, in **Settings > Security**.

## In the window

1. Turn on *Look for known security flaws* in *Settings*.
2. Open *Library* and click **Check security**. Every version in the library is checked, not only the
   newest.

   ![The library with the button Check security and the column Security](images/security.png)

3. Open an application to see its flaws, with the score and a link to each report. The newest version
   is shown first; click another one in the list to see the flaws in that.

   ![The flaws in 7-Zip 24.07, an older version picked in the list, the first one used in attacks](images/flaws.png)

| Security | Meaning |
|---|---|
| 3 known, worst 7.8 high | Three reports say that this version has the flaw |
| 1 may apply | A report is about the program but does not tell which versions. Read it and decide |
| Older versions with flaws: 2 | The newest version here is told first; two older ones in the library have known flaws |
| Used in attacks | CISA has seen the flaw used in real attacks. Start with these |
| None known | Nothing is reported. **It does not mean that the version is safe** |
| Could not be checked | The program could not be found in NVD, or a service did not answer |
| Not checked | The version came after the last check |

If a newer version has no known flaws, that is told too, also when it is not in the library yet.

## Which product it is

NVD has its own names for programs, such as `7-zip:7-zip`. Application Library matches the name and
the publisher, and shows what it found on the application's page. When it says *Could not be checked*,
or has matched the wrong product, click **Change** and tick the right one. If it is not listed, or
nothing is, type its name under *Another, as vendor:product*, as NVD writes it: search for the program
at [NVD](https://nvd.nist.gov/products/cpe/search). Tick more than one if NVD has the program under
several names, or choose *Not in NVD*.

*Not in NVD* stops the guessing, but the version still says *Could not be checked* unless a flaw is
found in another way: without a product in NVD, finding nothing tells too little to say *None known*. The application's
page then gives the reason *Somebody chose that NVD does not have it*.

The choice is kept in the library and applies to everyone who uses it.

## How long it takes

NVD answers five questions in thirty seconds, and an application takes two or three. A hundred
applications take about 25 minutes the first time. What is found is saved as it comes, and answers
from the last 20 hours are not asked for again.

It goes much faster with a [free key from NVD](https://nvd.nist.gov/developers/request-an-api-key).
Put it in the environment variable `NVD_API_KEY`.

## From the command line

```powershell
cd "$env:ProgramFiles\Application Library"
.\applib vulnerabilities
.\applib vulnerabilities 7zip.7zip
.\applib vulnerabilities Zoom.Zoom --product zoom:workplace_desktop
```

`--not-in-nvd` says that NVD does not have it, `--guess` forgets what was chosen, and `--json` gives
the result as JSON. It ends with one of these codes:

| Code | Meaning |
|---|---|
| 0 | No flaws are known |
| 10 | A version has flaws, or may have |
| 1 | Something could not be checked |

## What it does not find

- Flaws nobody has reported, or that a source has not published yet.
- Flaws in what an installer brings along, such as a library built into the program, and in the
  packages under *Dependencies*.
- Old reports without version numbers. NVD no longer looks into every report, and one that names no
  version is shown for a year.

The sources are [NVD](https://nvd.nist.gov/), [OSV](https://osv.dev/) for programs with their source
code on GitHub, and CISA's
[list of exploited flaws](https://www.cisa.gov/known-exploited-vulnerabilities-catalog). This product
uses the NVD API but is not endorsed or certified by the NVD.

Next: [A shared library](shared-library.md)
