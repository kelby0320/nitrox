# lookup — find a name's addresses

## Synopsis

```
lookup NAME
lookup NAME --server ADDRESS[:PORT]
```

## Description

`lookup` asks DNS for the IPv4 addresses of NAME and writes a row for each. It asks the DNS
servers the interfaces' leases name, in turn, and gives up after six seconds; the stack keeps the
answers it has had for as long as their records allow.

With `--server` it asks that server alone, and the stack's cache neither answers nor keeps the
result.

## Options

- `--server ADDRESS[:PORT]`: ask this server alone. ADDRESS is a dotted quad, and the port is 53
  where none is given.
- `--help`: show the usage and exit.
- `--version`: show the version and exit.

## Output

`Table<{name: String, address: String, ttl: Int}>`

A row for each address, `address` a dotted quad and `ttl` the seconds it is good for.

## Exit status

0 when the name has an address. 1 when it does not: no such name, no server answered within the
time or the last one asked failed to answer it, the name is too long or is not a name, too many lookups are being made at once, or there is
no network stack. 2 for an option it does not know, a missing or extra operand, or a `--server`
that is not an address.

## Examples

```
lookup example.com                         # its addresses
lookup example.com --server 10.0.2.3       # as that server answers
lookup example.com | sort ttl            # the shortest-lived first
```

## See also

`net(1)`, `ping(1)`, `connect(1)`
