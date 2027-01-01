# How Codex queues releases

The [release workflow](../../.github/workflows/fork-release.yml) lets one release run and keeps one pending. When another push to `main` enters the queue, [GitHub replaces the pending run](https://docs.github.com/en/actions/how-tos/write-workflows/choose-when-workflows-run/control-workflow-concurrency) and lets the active release finish.

For example, A starts building. B, C and D enter the queue in that order before A finishes. C replaces B, then D replaces C. After A finishes, D builds with the changes from B and C.

## Historical comparison

The comparison covers 82 successful production releases. The earlier sample covers 43 three-platform runs from [148](https://github.com/agoodkind/codex/actions/runs/52139103029) through [190](https://github.com/agoodkind/codex/actions/runs/52483438981). The recent sample covers 39 five-platform runs from [226](https://github.com/agoodkind/codex/actions/runs/52864614450) through [264](https://github.com/agoodkind/codex/actions/runs/53032973406).

The original workflow queued every push. The replay used each run's arrival time, individual job start and end times, platform compilation times and publication timestamp. Only the sequential rows show observed results. The other rows estimate how alternative policies would have handled those arrivals.

For comparison, the two-build simulations always protected the oldest build. A newer push could replace the second build until the cutoff or until all platforms finished compiling, whichever came first. Once both builds had protection, only the newest pending run waited. Finished builds published in order. The replay tested cutoffs from zero to 3,600 seconds in one-second increments. The lowest average wait in both samples occurred between 725 and 921 seconds, inclusive.

## Time to publication

Wait time starts when GitHub receives a push and ends when the first release containing that change becomes public. The table reports minutes per change.

| Policy | Earlier average | Recent average | Recent maximum |
| --- | ---: | ---: | ---: |
| Sequential (observed) | 69.7 | 202.4 | 400.5 |
| One active, newest pending | 41.1 | 42.3 | 66.1 |
| Two active, zero minutes | 38.8 | 42.5 | 64.7 |
| Two active, 5 minutes | 36.5 | 43.8 | 64.8 |
| Two active, 10 minutes | 35.1 | 40.8 | 74.8 |
| Two active, 12 minutes | 35.1 | 36.0 | 57.9 |
| Two active, 13 minutes | 35.1 | 35.4 | 57.9 |
| Two active, 15 minutes | 35.1 | 35.4 | 57.9 |
| Two active, 20 minutes | 37.1 | 35.4 | 57.9 |

## Runner usage

One machine working for one minute consumes one runner minute. The table covers the 39 recent releases. The replay counts work until each job finishes or stops and counts publication until the release becomes public. The observed total includes job cleanup. The cancellation column counts only builds that had already started.

| Policy | Publications | Active builds canceled | Runner minutes |
| --- | ---: | ---: | ---: |
| Sequential (observed) | 39 | 0 | 5,510 |
| One active, newest pending | 18 | 0 | 2,372 |
| Two active, zero minutes | 27 | 0 | 3,787 |
| Two active, 5 minutes | 26 | 4 | 3,736 |
| Two active, 10 minutes | 25 | 11 | 3,638 |
| Two active, 12 minutes | 24 | 14 | 3,487 |
| Two active, 13 minutes | 24 | 15 | 3,608 |
| Two active, 15 minutes | 24 | 15 | 3,608 |
| Two active, 20 minutes | 24 | 15 | 3,608 |

Keeping one active build and the newest pending run reduced estimated average wait from 202.4 to 42.3 minutes in the recent sample. Two concurrent builds with a 13-minute cutoff saved another 6.9 minutes per change but consumed 1,236 more runner minutes.

The replay assumed immediate dispatch and cancellation and reused historical build durations. Runner availability, scheduling order and cache reuse can change actual results.
