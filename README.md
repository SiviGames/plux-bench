# plux-bench

[Українською](README.uk.md)

A small Windows tool that records what Task Manager shows for the programs you
pick and turns it into a report: one HTML file that opens in any browser without
the internet, plus a CSV with the raw numbers.

![A report with generated example data](docs/report.png)

*(The picture shows generated example data, not a measurement of real programs.)*

- Pick programs by name. All their processes, children included, are found and added up.
- Every second: CPU, memory, GPU, video memory, disk, network, number of processes. The whole system separately.
- Put a mark at any moment ("joined voice", "screen sharing on"). It appears on the graphs, and the tables are split at the marks.
- Average, maximum and 95th percentile, programs side by side.
- Only reads system counters. Nothing is injected into other programs, and they are not even opened.
- Every program is measured in the same way; there are no special cases.
- One `.exe`, no installation. The report also shows what plux-bench itself has used.

## Download

Take `plux-bench.exe` from [Releases](https://github.com/SiviGames/plux-bench/releases/latest).
Windows 10 or 11, 64-bit.

The file is not signed, so Windows SmartScreen may warn about an unknown
publisher: *More info → Run anyway*. To check the download, compare the output of

```
certutil -hashfile plux-bench.exe SHA256
```

with `plux-bench.exe.sha256` from the same release.

## Use

**Window:** start `plux-bench.exe`, tick the programs, press *Start*.

| Keys | |
|---|---|
| Ctrl+Shift+F9 | start / stop |
| Ctrl+Shift+F10 | put a mark (works from any window) |

After *Stop* the report opens in the browser. The files are in `Documents\plux-bench`.

**Command line:**

```
plux-bench record discord firefox          until Ctrl+C
plux-bench record discord -d 10m           ten minutes
plux-bench record "Chat=discord,slack"     several names counted as one program
plux-bench record "disc*"                  names that start with "disc"
plux-bench list                            names of the running programs
plux-bench --help
```

While recording, type a text and press Enter to put a mark. The files appear in
the current folder, or where `--out` says.

**Administrator rights** are optional. Windows gives two things to administrators
only: network per program, and how much of a program's reading and writing really
reached the disk. Without the rights the report says so instead of guessing.

## Where the numbers come from

| Number | Source | Meaning |
|---|---|---|
| CPU | `NtQuerySystemInformation`, cycles per process, against the processor's time stamp counter | 100 % = all logical processors busy. One busy thread on a 16-thread processor is 6.25 % |
| CPU, column `cpu_time_pct` in the CSV | the same call, kernel + user time | The classic formula. Too coarse for programs that work in very short bursts |
| CPU of the system | `GetSystemTimes` | |
| Memory | the same call, private working set | The "Memory" column of Task Manager |
| Commit | the same call, private commit | "Commit size" in Task Manager's *Details* |
| GPU | performance counter `GPU Engine\Utilization Percentage` | The busiest engine (3D, video encode, ...), like Task Manager, not the sum of engines |
| Video memory | `GPU Process Memory\Dedicated Usage` (and `Shared Usage` in the CSV) | |
| Disk, administrator | process disk counters of the kernel | Bytes that really went to or came from a disk |
| Disk, no administrator | process I/O counters | Every read and write: cached files, pipes and devices too. **Much larger** for browser-based programs; not comparable with Task Manager |
| Disk of the system | `PhysicalDisk(_Total)` | |
| Network, administrator | kernel events `Microsoft-Windows-Kernel-Network` (TCP and UDP) | Useful data without packet headers. Traffic within the computer is left out. Only sizes are read, never content or addresses |
| Network of the system | `GetIfTable2`, physical network cards | With packet headers |

**Which processes belong to a program.** A process whose name matches; and any
process started by one that belongs. A name matches if it is equal to yours or
continues it with a separator (`discord` → `Discord.exe`, `discord-helper.exe`,
but not `discordant.exe`). Every process is counted once. The report lists the
executables that were counted.

## Accuracy

- CI starts programs with a known load on a real Windows and compares: one busy
  thread, 200 MB of memory, 64 MB written, 2 MB sent. See [tests/real_counters.rs](tests/real_counters.rs).
  There is no GPU in CI, so the GPU numbers are as good as the Windows counters.
- Sampling is once per second. A process that starts and ends between two samples
  is not seen, and the last fraction of a second of every process is lost.
  Peaks shorter than a second are averaged over that second.
- The CPU number may differ from Task Manager: Windows 10 and older versions of
  Windows 11 show "utility" there, which grows with the clock speed. plux-bench
  shows the share of time.
- Memory does not include pages shared with other programs, so the sum over all
  programs is less than the memory in use.
- Some video drivers report video memory with a delay or count shared surfaces
  twice. That is visible in Task Manager in the same way.
- Network events arrive up to about a second late.
- "—" means "not measured". It is never replaced with zero.
- **p95**: 95 % of the seconds were not above this value.

## Reproducing a measurement

1. Restart the computer, wait a few minutes, close everything not needed.
2. Laptop: plugged in, the same power mode every time.
3. Run plux-bench as administrator.
4. Start the programs, give them a minute to settle.
5. Do the same steps with the same timing in every run and put a mark at every step.
6. Record at least five minutes per step, at least three runs. Compare the runs
   with each other first: a difference between programs that is smaller than the
   difference between the runs means nothing.
7. Publish the CSV together with the report. The footer has the version of
   Windows, the processor, the video card and the memory. There is no user name,
   computer name or path in the files; the texts of your marks are in them.

## Build

```
cargo build --release
```

Rust with the MSVC toolchain and the Windows SDK. The only dependency is
[`windows-sys`](https://crates.io/crates/windows-sys) (MIT OR Apache-2.0).

FPS in games is not measured; it may come later through PresentMon.

## License

[MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your choice.
See [CONTRIBUTING.md](CONTRIBUTING.md) to take part.
