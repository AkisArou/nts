# Packed relative relocations in native executables

The plain and packed arms relink the same program and runtime objects with
the same ISA. Both arms match Node. Packed `size-json` keeps its independent
glibc 2.38 requirement and runs on a glibc 2.38 loader. Its `.rela.dyn`
shrinks from 16,416 to 192 bytes and its `.relr.dyn` occupies 256 bytes.

| Program | C stripped bytes | LLVM stripped bytes | C user instructions | LLVM user instructions |
|---|---:|---:|---:|---:|
| `size-json` | 322,888 → 306,584 | 322,888 → 306,584 | 171,338 → 173,818 | 171,495 → 174,115 |
| `size-hello` | 113,968 → 114,048 | 113,968 → 114,048 | 143,078 → 143,821 | 143,078 → 143,821 |
| `awfy-bounce` | 146,736 → 146,816 | 146,736 → 146,816 | 307,969 → 309,064 | 308,001 → 309,110 |
| `awfy-list` | 146,752 → 146,832 | 146,752 → 146,832 | 473,888 → 474,743 | 474,106 → 474,708 |
| `awfy-permute` | 146,752 → 146,832 | 146,752 → 146,832 | 506,228 → 506,970 | 505,020 → 505,855 |

The arrows run from plain to packed. Instruction counts are medians of
seven whole launches. Each AWFY launch calls the case once with its
declared seed.

The timing sitting launches new processes with warm files. It interleaves
500 plain and 500 packed launches in balanced pairs for each row under
`with-lock.sh` on CPU 4. The paired change is the median of the individual
packed-minus-plain times, with a 95% bootstrap interval. Faults are
per-launch medians.

| Program | Backend | Plain median (µs) | Packed median (µs) | Paired change (µs) [95% interval] | Minor faults plain → packed | Major faults plain → packed |
|---|---|---:|---:|---:|---:|---:|
| `size-json` | C | 199.13 | 196.54 | -2.53 [-3.41, -1.29] | 74 → 74 | 0 → 0 |
| `size-json` | LLVM | 198.69 | 200.91 | +2.12 [+1.11, +3.43] | 74 → 74 | 0 → 0 |
| `size-hello` | C | 178.94 | 178.29 | +0.40 [-0.71, +1.41] | 67 → 67 | 0 → 0 |
| `size-hello` | LLVM | 177.25 | 177.24 | +1.60 [+0.43, +2.33] | 67 → 67 | 0 → 0 |

LLVM took about two microseconds longer in the paired launches. Page
faults held across both backends. The change claims smaller relocation
data on disk and in memory for larger programs.

The sitting and object receipts are kept at
`~/.cache/nts-scratch/keep/nts-scratch/1910/launch-sitting.tar.zst`.
Its SHA-256 is `3dabc42e781695fab048102a4fbf8a0d6d982b79a480c896d062653b3dd3917f`.
