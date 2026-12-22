# 11 Disk use

**Goal:** see what fills the profile's disk, and get to what can be removed.

**Design:** `DESIGN.md`, Disk use. In the mockup: `⌘K`, then "disk use".

## Behaviour

- On the Colima page: total of the disk's size, a stacked bar, and a row for images, volumes, build cache, containers and other.

| Row         | From `/system/df`                                      | Extra                                   |
| ----------- | ------------------------------------------------------ | --------------------------------------- |
| Images      | `LayersSize`; **not** the sum of image sizes, which counts shared layers more than once | "N GB can be removed", **Review** |
| Volumes     | Sum of `UsageData.Size`                                | "N GB can be removed", **Review**       |
| Build cache | Sum of `Size` where `Shared` is false                  | **Copy command**: `docker builder prune` |
| Containers  | Sum of `SizeRw`                                        | Count, and how many are stopped         |
| Other       | Used space on the data disk, less the rows above, at least 0 | "Container logs and Docker's own files" |

- **Can be removed** is what 10 allows in bulk, not Docker's own `Reclaimable`: Docker counts data volumes as reclaimable. For images, use `Size` less `SharedSize`, and say "at least".
- **Used space** needs `df` inside the VM: `colima ssh --profile <name> -- df -B1 /var/lib/docker`. It only reads. If it fails, leave out the Other row and add up the rest. On Colima 0.10.3 this path is the data disk, the one whose size `colima list` gives. Linux is on a separate disk (`/`, 20 GB) and is not counted. On a profile without a separate data disk, the numbers include Linux.
- **Review** opens that section with only the removable items, in all projects, and **Show all** to leave.
- Nothing is removed on this page. Build cache has no clear button, because the app never calls a prune endpoint. Copied commands include `--context` for the profile.
- Read when the page opens, and on **Refresh**. Show the page at once, with a spinner in this part only.
- A stopped profile shows the size of its disk and "Start it to see what uses it".

## CLI

`disk`, with the same rows. The sums are made in `engine`.

## Acceptance

- Unit tests on a recorded reply, including shared layers, missing sizes (`-1` means unknown) and empty lists.
- The rows add up to the total shown.
- **Review** never lists a likely-data or unknown volume.
