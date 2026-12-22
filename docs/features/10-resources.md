# 10 Volumes, images, networks

**Goal:** see what each project has, what uses it, and clean up without losing data.

**Design:** `DESIGN.md`, Links, and Rules 4 and 5; `PLAN.md`, all Safety rules.

## Behaviour

- Grouped by project like containers, never by status. Project from the Compose label, else from the containers that use it. Used by several: **Shared**. Otherwise: **No project**.
- **Row:** name, status, used by, size. **Used by** is a link for 1 container and opens a list for more.
- Links from container details (03) now work.

| Status      | Applies to        | When                                                               | Removal                 |
| ----------- | ----------------- | ------------------------------------------------------------------ | ----------------------- |
| In use      | Volume, image     | Any container uses it, also a stopped one                          | None                    |
| In use      | Network           | A running container uses it                                        | None                    |
| Unused      | Image, network    | Not in use                                                         | Tick, in bulk           |
| Rebuildable | Volume            | Not in use, matches a pattern in `rebuildable`, is not likely data | Tick, in bulk           |
| Likely data | Volume            | Not in use, was mounted at a database path, or is named like one   | One at a time, type its name |
| Unknown     | Volume            | Anything else                                                      | One at a time, type its name |

- **Likely data wins** over a rebuildable pattern.
- Database paths: `/var/lib/postgresql`, `/var/lib/mysql`, `/data` and below, `/var/lib/redis`, `/bitnami`. Names with `pgdata`, `postgres`, `mysql`, `mariadb`, `mongo`, `redis` or `db`. An unnamed volume whose container is gone has no path left, so it is **Unknown**.
- New config key: `rebuildable = ["-venv$", "node[-_]modules$"]`. There is no built-in pattern.
- Leave out Docker's own networks `bridge`, `host` and `none`.
- An image with several tags is one row. Removing it removes all tags, and the dialog lists them.
- Images without a tag show as `<none>` with a short ID.
- **Remove** appears in the project's header once something is ticked, and acts on that project's ticks only.
- Read each item again right before deleting it. Never use force for a volume or an image. Report each failure and go on.

## CLI

`volumes`, `images` and `networks`, with the same statuses, and `rm` for each. Removal is two steps (13). A likely-data or unknown volume is refused without a terminal. `--removable` lists only what can be removed in bulk.

## Sizes

Volume sizes come only from `/system/df`. It can take many seconds, so list first with "…" for the size, then fill in. Ask only for volumes when that is all you need, keep the result for 5 minutes, and never run 2 at once.

## Acceptance

- Unit tests for every status, and for likely data over rebuildable.
- An unnamed Postgres volume is never in a bulk removal, before or after its container is removed.
- Live tests with labelled objects: remove an unused volume, image and network; a volume that comes into use while the dialog is open is not removed.
- The code has no call to a prune endpoint, and a test or lint checks that.

## As built

- `engine/src/resources.rs` holds every rule: statuses, what a removal needs, and the read right before each delete. `Engine::resources`, `volume_sizes`, `plan_resource_removal` and `remove_resources` are for all front ends. A plan with `type_name` needs that name typed.
- A volume with data goes **alone**. The engine refuses it next to other items, not only the window.
- `db` counts as a word, or at the start or end of one, so that `sandbox-venv` is not a database. The other names count anywhere.
- An unnamed volume is never rebuildable, whatever the pattern. It is shown and typed by the first 12 characters of its ID.
- An image is removed name by name and without its untagged parents (`noprune`), because Docker wants force to remove one with several names by its ID.
- A network that only stopped containers use can be removed. The question says that they need it to start again.
- The Docker library cannot send the `type` filter of `/system/df`, so the engine adds it to the request. Before that, the question before deleting a profile never showed the size of its volumes.
- The window reads the 3 lists together, when Docker reports a change or a container starts or stops. Sizes are read only while Volumes is open.
- A section keeps the selected project of the one before. The containers' open tab waits until its section is opened again.
- `Space` ticks, `⌘⌫` removes what is ticked in that project or else the current row, `↩` follows **Used by**. `⌘K` can select all that is removable in a project.
- In a narrow window, the status and **Used by** share a column.
- `limeade volumes --sizes` waits for the sizes. Without it they are `null`.
- Changing `rebuildable` needs a new start of the app.
- A click on a row opens its details at the right, as for a container. `↩` opens them first, and then follows **Used by**.
- **Clean up**, at the right of the tab bar, lists what can go in bulk in all projects, and stopped containers. Nothing is ticked at first. It uses the plans of the engine, one per kind, so rules 4 and 5 hold there too: a volume that may hold data is only counted, with a link to the list. The CLI has the same with `--removable` and `rm`.
- A project whose last container was cleaned up leaves the list, unlike one that went down with **Compose down**. Projects without containers have a group of their own in **Clean up**. They are only forgotten: nothing is deleted.
