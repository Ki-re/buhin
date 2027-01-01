# Security policy

## Supported versions

Only the latest release gets security fixes.

## Report a vulnerability

Use [private vulnerability reporting](https://github.com/Ki-re/buhin/security/advisories/new).
Do not open a public issue or pull request.

Say which version and interface is affected (command line, MCP server, `buhin serve` or
`buhin-server`), how to reproduce it, and what an attacker gains. Use invented data, never
real tokens.

Most useful are reports about `.buhin` packages that harm the one who imports them, access to
`buhin serve` or `buhin-server` without the right token where one is required, operations that
reach files they should not, and tokens that leak into output or logs.
