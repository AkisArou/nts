# 1140 — empty memory cgroups starved reclaim into global OOM kills

Issue #1369, 2026-12-04. The machine kept taking global OOM kills
(`CONSTRAINT_NONE`) even with `vm.watermark_boost_factor=0`,
`memory_recursiveprot` off, and swap and file cache free. Kernel 7.3.4-arch
uses MGLRU (`lru_gen` 0x0007).

## What the host showed

- All 31 global kills read `all_unreclaimable=yes`, and zram reported no
  failed writes.
- The user manager held about 3,300 online memory cgroups. Almost all were
  nts slices that systemd had created implicitly as the missing ancestors of
  a slice started deep below a rank slice. They were bound to nothing and
  never stopped. `ranks.test.ts` started a slice seven levels below its rank
  slice, and `background.test.ts` two levels below; each run left the
  ancestors behind, at about 65–75 an hour.
- During a failing episode, direct reclaim scanned about 3.6 pages per stall.
  During an earlier, healthy episode of real pressure it scanned about 60.
- Two other explanations were refuted:
  - Protections (`memory.low`): #1351's no-protection arm still had 7 kills.
  - The machine line: kills came at 12–14 GiB MemAvailable.

## The counterfactual

These are VM cells on the host's kernel, with #1351's guest init and workload
read-only. Every cell runs the same pressure for 420 s: 4 workers, a 1,800 MB
burst at 60 s, no recursive protection, no boost. Only the LRU and the
memory cgroups differ.

| cell | LRU | extra memory cgroups | global OOM kills |
|---|---|---|---:|
| H1 | MGLRU | 2,400 with a little cache each | 3 |
| H1b | MGLRU | 2,400 with a little cache each | 2 |
| H4 | MGLRU | 2,400 empty | 3 |
| H6 | MGLRU | 900 empty | 0 |
| H5 | MGLRU | 300 empty | 0 |
| H3, H3b | MGLRU | none | 0, 0 |
| H2, H2b | classic | 2,400 with a little cache each | 0, 0 |

Kills need both MGLRU and thousands of memory cgroups, and empty ones are
enough. That much is measured.

How the kernel gets there was read from the 7.3 source, not traced, because
tracing reclaim needs root. A memory cgroup that comes online joins the tail
of a random bin in MGLRU's old memcg generation
(`include/linux/mmzone.h`: "An onlining memcg is added to the tail of a random
bin in the old generation"). That is the same generation root reclaim walks
(`shrink_many`). There, `shrink_one` rotates an lruvec too small to reclaim
from (`lruvec_is_sizable`) without scanning it. Thousands of empty lruvecs
in the walked generation would then take reclaim's passes while yielding
nothing, which fits the low scan per stall above and the kswapd and direct
reclaim give-ups. The host and the VM cells show the outcome; this step
between them is inferred.

## Decisions

- **Stop the leaked slices once** (approved; done 2026-12-04 10:33Z). This
  selected nts-r* slices whose whole subtree held no process and that had
  been active for more than an hour. It stopped 630 top slices, 3,110 with
  their descendants, and online memory cgroups fell from 3,317 to 215.
- **Refuse the placement that leaks** (the #1369 change). A slice may start
  only under a rank slice or a slice an owner holds, and a unit's `--slice`
  may not create a slice implicitly outside a held one. The test-host audit
  limits slice placements to reviewed producers. The hourly count stops an
  empty, unbound, implicit nts slice older than an hour.
- **Disabling MGLRU is held.** It would also end the kills (H2, H2b), but it
  is a system change, raised only if a global OOM recurs once the leak is
  closed.

## Evidence

Raw output is kept in `~/.cache/nts-scratch/1369/`.

| file | SHA-256 |
|---|---|
| `vm/cells/H1-mglru-memcgs/serial.log` | `d15b2644dc8e66b8b680f4b4c0051e450d2598288c9e7632f575fe92182a3bc4` |
| `vm/cells/H1b-mglru-memcgs/serial.log` | `52abe94fe702a4ded403b5f6d482bcb7c9a890e8b025d742419a8dbf60aea0c8` |
| `vm/cells/H2-classic-memcgs/serial.log` | `730439d288e2dfd159c7a3f206f33377be7ea337aaf3d990239cebc1a7fb7dc8` |
| `vm/cells/H2b-classic-memcgs/serial.log` | `e3cf0cb5eb285211eddef03824505d445857608b9778e29e5e05aabb24739631` |
| `vm/cells/H3-mglru-nomemcgs/serial.log` | `7a95674f6b1f65005b39f1b88cad1d36d4382f044567b49241b84b07a7ab0cfd` |
| `vm/cells/H3b-mglru-nomemcgs/serial.log` | `a54a878a50065f7a75b2113a8b18f64fa831ce3955498d3e7f0882702a6133b3` |
| `vm/cells/H4-mglru-emptymemcgs/serial.log` | `8634f762d8e1088f65115d13feb4e326ae770f1bf69e629589f20bbc9927f5a5` |
| `vm/cells/H5-mglru-empty300/serial.log` | `a39498d27e8df45e6c4fb5f495b6b46f805ccc564f91b9ed78737895fe78273f` |
| `vm/cells/H6-mglru-empty900/serial.log` | `bd69396f1108417fa904627a1a1d883a9df5151c747fd8730c8b1c660b6403e9` |
| `vm/cell.sh` (one cell's boot) | `c716162acac6940748e0fd115de8518b7a6345c821b1186721181c35d1caf8c9` |
| `leaked-stop-20261204T103312Z.txt` (the one-time stop's list) | `1080feb798e31141ac9bacf12bd7cd022bd9af3c33bb8667f5965430d816a8c9` |
| `old-shape-control.log` (main's code leaves 5 ancestors per deep start; the change refuses it and leaves none) | `2c3084cc6dde6020a04ee0d695ad6a31688acad66d1edc85defed3f91a34823a` |
| `sampler.ts` (the host's reclaim sampler; samples in `samples/`) | `eb67709f8cab65e4040ff146df7ec1c5ec013a8b06261bfa09311159967b524d` |
