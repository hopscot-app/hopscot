# Hopscot performance on Linux and the ThinkPad

**13 December 2026 · development hardware · idle measurements and renderer timings**

The daemon is light when idle on both laptops. Keeping the product GUI open is
the larger steady RAM cost. Aperture is the heavier crossing effect, especially at
4K, while the CPU cost of rasterizing Glow was small at both tested resolutions.

## Measured idle overhead

Each measurement used 30 samples about one second apart. For the GUI runs, the
window was open and idle after five seconds of startup. These are development
builds. The running daemons were the earlier Glow candidates. The GUI was the
existing egui product preview with the local daemon available.

| Machine | Process and workload | Mean CPU, % of one logical CPU | Median resident RAM | Median attributed or private memory |
|---|---|---:|---:|---:|
| Linux | Daemon, GUI closed | 0.52% | 24.1 MiB RSS | 21.7 MiB PSS |
| Linux | Daemon, GUI open | 0.44% | 24.1 MiB RSS | 21.7 MiB PSS |
| Linux | GUI open, idle | 3.59% | 159.9 MiB RSS | 73.8 MiB PSS |
| Windows | Daemon, GUI closed | 0.27% | 3.1 MiB working set | 1.8 MiB private commit |
| Windows | Daemon, GUI open | 0.69% | 3.1 MiB working set | 1.8 MiB private commit |
| Windows | GUI open, idle | 1.70% | 103.7 MiB working set | 36.5 MiB private commit |

The Linux daemon and open GUI together accounted for approximately **95.5 MiB
PSS** during the GUI sample. PSS apportions shared resident pages across
processes. Windows working set is resident memory, and private commit is
process-owned committed memory that can include pages outside RAM. Read the
columns within each OS. CPU is the change in accumulated process CPU time divided
by elapsed time. 100% would represent one logical CPU fully busy.

- **Linux:** AMD Ryzen 5 PRO 2500U, 8 logical CPUs, about 14.6 GiB usable RAM,
  Arch Linux and KDE Plasma Wayland.
- **Windows:** Intel Core i3-7100U, 4 logical CPUs, about 15.9 GiB reported
  physical RAM, Windows 11 Pro.
- **Counters:** Linux used `/proc/<pid>/stat` and `smaps_rollup`.
  Windows used PowerShell `Get-Process` for CPU time, working set and private
  commit. Resident figures exclude separate compositor, driver and GPU costs.
  The Linux laptop was in normal desktop use with background builds during part
  of the idle sampling. These are process measurements, with no controlled
  comparison between operating systems.

## Cost of drawing one crossing frame

The optimized Rust renderer was sampled separately on the Linux laptop using
the code from `3a9afdd`. A standalone harness drew into the same premultiplied
pixel buffer the overlays use. Each case used default settings, a departure from
the middle of the left edge, one warmup pass and eight measured passes over the
60 Hz timeline. These are CPU raster timings. They exclude creating a window,
uploading the pixels, compositor scheduling and end-to-end cursor latency.

| Reference monitor size | Effect | Measured frames | Median per frame | 95th percentile | Pixel buffer |
|---|---|---:|---:|---:|---:|
| 1920 × 1080 | Glow | 88 | 0.020 ms | 0.033 ms | 207 KiB |
| 1920 × 1080 | Aperture | 304 | 2.37 ms | 2.61 ms | 63 KiB |
| 3840 × 2160 | Glow | 88 | 0.029 ms | 0.031 ms | 827 KiB |
| 3840 × 2160 | Aperture | 304 | 14.73 ms | 16.10 ms | 250 KiB |

60 Hz allows about **16.7 ms per frame**. Aperture at 4K left less than 1 ms of
that budget at the 95th percentile before overlay work. Larger settings and
corner geometry can change the render cost. Glow’s CPU fill is cheap, but its
wider buffer still has to be uploaded to the overlay. On X11/XWayland there is
also a client-side byte staging buffer. The table shows a single pixel buffer
only.

## What still needs measuring

- CPU and memory while actively crossing between laptops, including key and mouse
  event rates, capture and injection latency, and compositor/GPU work.
- The new settings sync when peers are sharing, and costs of larger effects or
  faster repeated crossings.
- Release builds, GUI navigation and startup peaks, and battery impact.
- The future GUI can use the current figures as a baseline. New previews,
  continuous animation and toolkit or renderer changes can move those numbers.

## Beam follow-up

The same optimized raster harness measured Beam from `5a20714`, with 288
frames per size. A Windows cross-build was running on the Linux laptop during
this sample, so treat the high percentiles as preliminary.

| Reference monitor size | Median per frame | 95th percentile | Pixel buffer |
|---|---:|---:|---:|
| 1920 × 1080 | 0.73 ms | 3.53 ms | 93 KiB |
| 3840 × 2160 | 2.82 ms | 6.14 ms | 371 KiB |

The timing covers rasterization only. It does not measure upload, compositor
work or live handoff latency.

## Flint follow-up

Same Linux laptop, optimized raster-only benchmark, default Flint preset,
left edge midpoint, eight measured passes at each size. Values in milliseconds.

| Monitor | Departure median / p95 | Arrival median / p95 | Peak pixel buffer |
|---|---:|---:|---:|
| 1920 × 1080 | 0.015 / 0.170 | 0.054 / 0.177 | 122 KiB |
| 3840 × 2160 | 0.047 / 0.414 | 0.158 / 0.566 | 485 KiB |

Flint paints eight departing sparks for the first 140 ms, or up to twelve
arriving sparks. Its renderer allocates no heap memory per frame. Overlay
creation, pixel upload, compositor work and live input latency are outside
this measurement. No per-frame work runs for Flint while idle.
