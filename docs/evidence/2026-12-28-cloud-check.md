# Cloud graphics card check, 28 December 2026

- Machine: Runpod, 1x NVIDIA RTX 2000 Ada (16 GB), $0.24 per hour, driver 595.112.13, Vulkan
- Image: `runpod/pytorch:1.0.2-cu1281-torch280-ubuntu2404`
- Code: commit 20ec7e1; Rust 1.96.0
- Result: 14 unit tests and 5 real-model tests passed. The macOS-only sandbox tests were not run.

| Check | Largest difference |
|---|---|
| Scores, graphics card against CPU (0.6B) | 0.00011 |
| Training gradients, graphics card against CPU (0.6B, 392 matrices) | 0.014% |

| Conversation length | 0.6B writing speed |
|---|---|
| 16 tokens | 57 per second |
| 256 tokens | 48 per second |
| 1,024 tokens | 34 per second |

Seconds to compute the training gradient of one example (rank 16, half the tokens learned):

| Length | 0.6B | 1.7B |
|---|---|---|
| 128 tokens | 0.90 | 2.01 |
| 256 tokens | 1.63 | 3.83 |
| 512 tokens | 3.27 | 7.67 |

Highest graphics memory seen, sampled once a second: 6.0 GB.

## Setup needed on a new machine

Vulkan failed at first with "no usable graphics card". It needs:

- environment variable `NVIDIA_DRIVER_CAPABILITIES=all` when the machine is created
- `apt-get install -y libegl1 libgl1 libx11-6 libxext6`
