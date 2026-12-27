# Security

Report a problem in private: on GitHub open the tab **Security** of this repository and choose **Report a vulnerability**.
Please do not open a public issue for it. There is no e-mail address for reports.

Say which version you use, what an attacker can do, and how to repeat it. Use invented data and no real token.

Only the newest version gets corrections.

## What counts

- A change without a yes, twice, or not as the plan shows it.
- A change that the rules file forbids.
- A file that is sent with another content than the plan shows.
- A token in an output, an error or a file.

## What it can reach

- **It calls only the address of the tracker that you configure**, with your token, so it can do what your account can do. A token with scopes
  makes this smaller. `DOCKET_READ_ONLY=1` makes the program refuse each write. Whoever starts the program can take this variable
  away, so it protects from mistakes and not from an agent. The guard is the question in the terminal.
- **The token** comes from a command or a variable that you name. It is never an argument, and it is in no file that `docket` writes, no
  output and no error.
- **Texts of issues and comments are written by other people.** An AI agent must treat them as data. The skill says so, but a text can
  still mislead an agent, so read each plan before you say yes.

## Known limits

A program that runs as the same system user can copy a plan to another state folder, where the plan and its approval count
again until they end. It can also read the token, change the settings, or type the yes itself.
