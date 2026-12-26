# Security

Report a vulnerability privately through **Report a vulnerability** on the
repository's Security tab.

Sidestage separates agents so they do not collide. It does not contain a hostile
program: apps run as your user, with access to your files.

It loads a DLL into the apps it starts, and into their child processes. It never
loads it into programs that were already running. Antivirus software may still
object to this. Releases are not signed yet; check a download against its
published SHA-256.
