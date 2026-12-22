# 04 Container actions

**Goal:** start, stop, restart and remove one container or a whole project, safely.

**Design:** `DESIGN.md`, Structure (actions) and Rules 4 and 5; `PLAN.md`, Safety rules 2, 3 and 6.

## Behaviour

- **Row:** restart and stop when running; start and remove when stopped. **Header and project panel:** start acts on stopped containers, restart and stop on running ones. Nested worktrees are left alone. A disabled button says why in its tooltip.
- Start, stop and restart run at once. **Remove** and **Compose down** ask first.
- While it runs, the row shows a spinner and its buttons are off. The rest of the app stays usable. The result comes from the next list, not from guessing.
- Stop uses the container's own stop timeout. Offer **Force stop** only after that has passed with no result.
- A group action runs at most 4 at a time, and goes on when one fails.
- **Remove** works on stopped containers only and never passes `v=true`. If the container has an unnamed volume (the volume's label `com.docker.volume.anonymous`), the dialog says that the volume stays but a new container will not use it.

## Did not start

- The row shows **Did not start**, and details show the reason. Clear it on the next start.
- Plain text for the known cases: port in use, missing image, missing mount folder, missing network. For others, show Docker's message.
- A start that works but exits within 2 s is reported as "Stopped right after starting, exit code N", with a link to its logs.
- Group result: "9 started, shop / admin did not", with one message, not one per container.

## Commands

`Start(ids)`, `Stop(ids)`, `Restart(ids)`, `Remove(id)`. Each returns one result per container.

## CLI

`start`, `stop`, `restart` and `rm`, for containers or `--project <name>`. `rm` is two steps (13). The unnamed volume warning is in the result of the first step.

## Acceptance

- Live tests on labelled containers cover all 4, including a port conflict and an image that exits at once.
- A test proves that removing a container leaves its named and unnamed volumes.
- A container removed elsewhere in the meantime gives "It no longer exists", and the list refreshes.
- Pressing a button twice sends one command.
- The confirm token (13) has engine tests: the same state gives the same token, and a changed item, profile or action gives another.

## As built

- **Force stop** is an action of its own, `Kill`, and `colimactl kill`. The app offers it only on a container whose stop ran out of time: its own stop time plus 5 s.
- A container that ends with exit code 0 right after its start counts as started. One-time jobs do that.
- A row stays busy after Docker's answer until the next list, for 2 s at most.
- `just live-write` runs the live tests. They use a local image with `alpine` in its name and pull nothing.
