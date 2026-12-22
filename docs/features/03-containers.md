# 03 Container lists and details

**Goal:** see every container of a project, and its details, at a glance.

**Design:** `DESIGN.md`, Structure and Rules 1 to 2.

## Behaviour

- **All projects:** one bordered panel per project, worktrees right after their parent. Fully stopped projects start folded. The header shows running count (`8/11`), loops and unhealthy ones, total CPU and memory.
- **One project:** a project panel, then a list that does not fold, with dim column titles. The panel has the name and actions; status, Compose file and parent (50%) beside CPU and memory (25% each); and links to the project's containers, volumes, images and networks.
- **Row:** status mark, name, image, port, CPU, memory, since, actions. In a narrow window, hide memory, then image, then CPU.
- **Port** opens `http://localhost:<port>`. With several, show the first and `+2`; details list all.
- **Details sidebar:** opens on click, at the right. Status, buttons, stats, then image, port, project, volumes, network and environment. In a narrow window it lies over the list. `Esc` closes it.
- **Environment values** are hidden until clicked, one by one or all with the eye beside **Environment**. Read them with an inspect when details open, keep them only while open, and never log them.
- **Links:** image, volume and network open their section, filtered to the right project, with that row highlighted. Until 10 is built, show them as text.
- Containers without a Compose project go in **No project**, which has no Compose actions.
- Rows keep their place when their state changes. CPU and memory come from 06; until then, leave those columns out.

## Empty

- No containers in the profile: a line of text and the command `docker --context <context> compose up -d`, with Copy. The context is `colima`, or `colima-<profile>`.
- No containers in a project after Down: see 12.

## Acceptance

- A container started from the CLI shows within 1 s.
- 500 containers scroll smoothly.
- The looping container has the loop mark, not the running one, also between two exits.
- A removed container closes its details and tab, with a message that says so.

## As built

- A row shows the service's name, or the rest of the container's name when several containers share a service.
- Environment values are hidden again when another container is shown. In the engine they are a `Secret`, which prints as `Secret(hidden)`.
- `limeade projects` also reports `looping` and `unhealthy` counts.
- Folds in the list are not saved.
- The details are wider in a wide window (320 to 520 px). Their left edge can be dragged, and a double click resets it. The width is saved, and the list keeps 420 px.
- The edges of the column titles can be dragged too, in the lists of containers, volumes, images and networks. What one column gains its neighbour loses. A double click resets the list. **Image** and **Used by** grow by themselves when there is space, until an edge was dragged.
- The first click of a double click opens the details, which can end up under the pointer. The second click opens the tab all the same.
