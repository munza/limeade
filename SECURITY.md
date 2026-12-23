# Security Policy

## Reporting a vulnerability

Report it privately through GitHub: the repository's **Security** tab → **Report a vulnerability**. Please don't open a public issue, and don't disclose it until it's fixed.

Include the version (`limeade --version`), your macOS version, the steps to reproduce it, and what an attacker could do. Leave out secrets, such as real environment values and logs. If an AI tool found it, say so, and confirm it yourself first.

You'll get a reply as soon as possible, and updates until it's fixed.

## Supported versions

The latest release. Update before reporting.

## Scope

Limeade runs with your permissions and can remove what is in Colima, so these are of particular interest:

- **Lost data.** Any way to delete a volume or a profile's data without the warning and the confirmation it should have.
- **Commands.** Limeade runs `colima`, `docker`, `brew` and your terminal, with names and paths that come from containers and Compose files. Anything that lets such a name run as a command is high severity.
- **Secrets.** Environment values are hidden in the app until you reveal them, and the command line tool prints only their names. Anything that prints, logs or saves them counts, and so do the logins in Docker's config file.
- **What a container controls.** Log lines, names and labels are shown in the app and the terminal. Escape codes or links in them that do more than show text count.
- **Files Limeade writes.** Its own are in `~/.config/limeade`, and it can add a setting to `~/.docker/config.json`. Any other write counts.

Out of scope: anything that already needs code running as you, or access to Docker's socket. The confirmation of the command line tool prevents mistakes. It is not a barrier against a program that can also run `docker` itself.

The app is not signed with an Apple certificate yet. That is known, and doesn't need a report.
