# Updates

A scan asks winget and Chocolatey for the newest version of everything in the library. It only
tells you what is new. You choose what is downloaded, and the versions you have stay.

## In the window

1. Click **Scan now**. The number beside *Updates* is how many newer versions there are.
2. Open *Updates*. Every update is ticked; clear the ones you do not want.
3. Click **Download selected**.

![The Updates page with three updates ticked](images/updates.png)

| Status | Meaning |
|---|---|
| Up to date | The newest version is in the library |
| Update available | There is a newer version |
| Not found in source | The source no longer has the application, or its id has changed |
| Failed | The application could not be scanned; the reason is shown with it |

A scan never changes to another kind of installer. If you keep the MSI and the new version is only
out as an EXE, the application is listed under *Problems* with that reason.

## From the command line

```powershell
cd "$env:ProgramFiles\Application Library"
.\applib scan
.\applib download --all-updates
```

`applib scan` ends with one of these codes, for use in scripts:

| Code | Meaning |
|---|---|
| 0 | Nothing is new |
| 10 | There are updates |
| 1 | At least one application could not be scanned, a record in the library could not be read, or the scan failed |

Add `--json` to get the result as JSON.

## On a schedule

This makes a task that scans every Monday at 07:00. Write your own folder instead of
`\\server\share\Installers`:

```powershell
$action = New-ScheduledTaskAction -Execute "$env:ProgramFiles\Application Library\applib.exe" -Argument '--library "\\server\share\Installers" scan'
$trigger = New-ScheduledTaskTrigger -Weekly -DaysOfWeek Monday -At 07:00
Register-ScheduledTask -TaskName "Application Library scan" -Action $action -Trigger $trigger
```

- The task runs as you, while you are signed in. Another account must have winget and be allowed to
  change the library. The SYSTEM account does not have winget.
- Write the share's address and not a drive letter: a task may not have your mapped drives.
- *Last Run Result* in the Task Scheduler is the code above, so `0xA` means there are updates.
- The result is saved in the library. Everyone who uses it sees it in *Updates*.

Next: [Known security flaws](security-flaws.md)
