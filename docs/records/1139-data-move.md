# #1139 data-move survey

The read-only survey started on 2026-11-30 at 09:32:31 EET. Root was on
`/dev/nvme2n1p2`, and `/mnt/nts-data` was on `/dev/nvme0n1p2`. Figures are
allocated bytes. Projections assume equivalent destination allocation,
retirement of the corresponding root backup and no concurrent disk changes.

| Phase | Bytes to copy | Available on root | Available on `/mnt/nts-data` |
| --- | ---: | ---: | ---: |
| Observed before | 0 | 49,182,744,576 | 490,032,795,648 |
| Full-check gate tree and target | 30,205,399,040 | 79,388,143,616 | 459,827,396,608 |
| Scratch root | 114,527,793,152 | 193,915,936,768 | 345,299,603,456 |

The gate tree measured 15,417,139,200 bytes and its separate target measured
14,788,259,840 bytes. The issue-scratch sweep judged 186 numbered directories
and identified zero folders for omission at the surveyed time (0 bytes).
It retained `nts-scratch/900` because
[the memory executable-roots record](memory-executable-roots-960.md#L98)
cites it. The two phases account for 144,733,192,192 allocated root bytes.

The detached pool slots accounted for 25,073,549,312 measured bytes outside
the projection. The old pool passed the alias check. Main's target measured
9,726,885,888 bytes, with no process user observed during the sample.

The survey printed three fstab rows.

```text
/mnt/nts-data/nts-full-check/tree /home/akisarou/.cache/nts-full-check/tree none bind,nofail,x-systemd.requires-mounts-for=/mnt/nts-data 0 0
/mnt/nts-data/nts-full-check/target /home/akisarou/.cache/nts-full-check/target none bind,nofail,x-systemd.requires-mounts-for=/mnt/nts-data 0 0
/mnt/nts-data/nts-scratch /home/akisarou/.cache/nts-scratch none bind,nofail,x-systemd.requires-mounts-for=/mnt/nts-data 0 0
```

Observed full-check blockers were `nts-full-check.service`,
`nts-full-check-gate.service`, `nts-full-check-count.timer`,
`nts-full-check-disk-census.timer` and
`nts-full-check-measure-a64cd5f1-c46a-4660-89cc-bfd72a1496e9.scope`.

Observed scratch-root blockers included both full-check timers, the two
Signalbox services and four agent scopes, and the issue-named units below.
The survey listed pool workers for #1210, #1200, #1241, #1139, #1175, #1222
and #893 as attached or unconfirmed.

```text
signalbox@nts.service
signalbox-console.service
signalbox-tmux-sb-agents-5034f3685215-1795886395723.scope
signalbox-tmux-sb-agents-5b174e8cb7bc-1795507108142.scope
signalbox-tmux-sb-agents-f0f4f05e891e-1795855990081.scope
signalbox-tmux-sb-agents-f1c9648f3967-1795854827757.scope
nts-1139-nofail-survey.service
nts-1175-review-profile.service
nts-1200-ledger-sampler.service
nts-1200-sampler.service
nts-1200-trial-capture.timer
```

The citation baseline contained 3,644 committed literal path tokens, 124
already missing. The repeat scan found zero newly missing.

- Dry-run stdout at `~/.cache/nts-scratch/1139/nofail-bind-dry-run-20261130T093231.log`,
  SHA-256 `62e74791d22a4a95f63ba4c2efb4cbbede717f7357c6d413e8c7f2b7905b7ecd`.
- Citation baseline at `~/.cache/nts-scratch/1139/nofail-bind-citations-20261130T093231.json`,
  SHA-256 `93ca8a7824c2edc69b08ea3ac176c3025ec5876e4ad934dbd6cae14dc954a35d`.
