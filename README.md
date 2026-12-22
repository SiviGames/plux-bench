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
- Every program is measured in the same way; there are no special modes for any product.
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

**Window:** start `plux-bench.exe`, tick the programs, press *Start recording*.

| Keys | |
|---|---|
| Ctrl+Shift+F9 | start / stop |
| Ctrl+Shift+F10 | put a mark (works from any window) |

The time of a mark is the moment of the key press, not the end of typing. An
exclusive full-screen game may minimize when the question for the label appears;
a borderless one does not.

After *Stop* the report opens in the browser. The files are in `Documents\plux-bench`.

**Command line:**

```
plux-bench record discord firefox          until Ctrl+C
plux-bench record discord -d 10m           ten minutes
plux-bench record "Chat=discord,slack"     several names counted as one program
plux-bench record "disc*"                  names that start with "disc"
plux-bench list                            names of the running programs
plux-bench window discord                  the window with a program selected
plux-bench --help
```

While recording, type a text and press Enter to put a mark. The files appear in
the current folder, or where `--out` says. A console opened as administrator
starts in the Windows folder; from there they go to `Documents\plux-bench`.

The CSV has a comma between the columns and a point in the numbers. If Excel puts
everything into one column, use *Data → From Text/CSV* with a comma as the
delimiter, then *Transform Data* and, for the columns with numbers, *Change Type →
Using Locale → English*.

**Administrator rights** are optional. Only the network per program needs them.
Without the rights the report says so instead of guessing.

## Where the numbers come from

| Number | Source | Meaning |
|---|---|---|
| CPU | `NtQuerySystemInformation`, cycles per process, against the processor's time stamp counter | 100 % = all logical processors busy. One busy thread on a 16-thread processor is 6.25 % |
| CPU on ARM computers | the same call, kernel + user time | There is no usable cycle counter there. The report says which of the two it is |
| CPU, column `cpu_time_pct` in the CSV | the same call, kernel + user time | The classic formula. Too coarse for programs that work in very short bursts |
| CPU of the system | `GetSystemTimes` | |
| Memory | the same call, private working set | The "Memory" column of Task Manager |
| Commit | the same call, private commit | "Commit size" in Task Manager's *Details* |
| GPU | performance counter `GPU Engine\Utilization Percentage` | The busiest engine (3D, video encode, ...), like Task Manager, not the sum of engines |
| Video memory | `GPU Process Memory\Dedicated Usage` (and `Shared Usage` in the CSV) | |
| Disk | the same call, disk counters of the process | Bytes that really went to or came from a disk |
| Disk, on Windows Server and before Windows 10 1709 | the same call, I/O counters | Windows does not count disk bytes per program there, so this is every read and write: cached files, pipes and devices too. The report says which of the two it is |
| Disk of the system | `PhysicalDisk(_Total)` | |
| Network (administrator only) | kernel events `Microsoft-Windows-Kernel-Network` (TCP and UDP) | Useful data without packet headers. Traffic within the computer is left out. Only sizes are read, never content or addresses |
| Network of the system | `GetIfTable2`, physical network cards | With packet headers |

**Which processes belong to a program.** A process whose name matches; and any
process started by one that belongs. A name matches if it is equal to yours or
continues it with a separator (`discord` → `Discord.exe`, `discord-helper.exe`,
but not `discordant.exe`). Every process is counted once; if several of your names
fit, it goes to the longest one. The report lists the
executables that were counted. Worth knowing:

- Windows Explorer starts everything you open from the desktop or the taskbar.
  Those programs do not count as its part.
- A browser that was opened by a link in a chat counts as a part of the chat. Start
  the browser first, or measure it as a program of its own.
- If a program was started by a small launcher that has already exited, it is only
  found by its own name.

## Accuracy

- Every change is checked by CI on Windows 11 and Windows Server: it starts programs
  with a known load and compares. One such run:

  | Load | Expected | Windows 11 (ARM) | Windows Server 2025 (x64) |
  |---|---|---|---|
  | One busy thread of four | 25 % | 24.9 % by time | 24.9 % by cycles, 25.0 % by time |
  | 200 MB of memory | 200 MB | 202 MB | 201 MB |
  | 64 MB written to disk | 64 MB | 64.00 MB on the disk | 64.00 MB, all I/O |
  | 2 000 000 bytes sent | 2.00 MB | 2.00 MB | 2.00 MB |

  GitHub offers Windows 11 only on ARM, where the same x64 program runs in
  emulation. A usual x64 computer with Windows 11 uses the CPU method of the last
  column and the disk method of the one before it; that pair is not tested in CI.
  There is no video card in CI either, so the GPU numbers are only as good as the
  counters of Windows. See [tests/real_counters.rs](tests/real_counters.rs).
- Sampling is once per second. A process that starts and ends between two samples
  is not seen, and the last fraction of a second of every process is lost.
  Peaks shorter than a second are averaged over that second.
- The CPU number may differ from Task Manager: Windows 10 and older versions of
  Windows 11 show "utility" there, which grows with the clock speed. plux-bench
  shows the share of time.
- Memory does not include pages shared with other programs, so the sum over all
  programs is less than the memory in use.
- Video memory per program is the weakest number here, and Task Manager's
  *Details* have it from the same counter. Memory shared by several processes of a
  program is counted more than once, and on Windows 10 the counter
  [may grow without a real leak](https://learn.microsoft.com/en-us/troubleshoot/windows-client/performance/gpu-process-memory-counters-report-wrong-value)
  each time a program releases its video memory and takes it again. Compare with the
  line of the whole system, which does not have this problem.
- Network events arrive up to about a second late. If Windows drops some of them, the
  report says so and leaves those seconds empty.
- "—" means "not measured". It is never replaced with zero.
- **p95**: 95 % of the seconds were not above this value.

## Reproducing a measurement

1. Restart the computer, wait a few minutes, close everything not needed.
2. Laptop: plugged in, the same power mode every time.
3. Run plux-bench as administrator if you need the network.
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
