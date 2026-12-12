# ping — send echoes to a host

## Synopsis

```
ping HOST
ping HOST --count N
```

## Description

`ping` sends ICMP echoes to HOST and writes a row for each as it is answered. HOST is a dotted
quad, or a name, which is looked up first and its first address used. The echoes are numbered from
0, carry 56 bytes, and are sent a second apart. One that is not answered within six seconds gets a
row with no time.

Ctrl-C ends the run early. The rows already written stand.

## Options

- `--count N`: send N echoes, from 1 to 1000. Four where not given.
- `--help`: show the usage and exit.
- `--version`: show the version and exit.

## Output

`Table<{seq: Int, address: String, ms: Float}>`

A row for each echo: its number, the address it went to, and the round trip in milliseconds, null
where nothing came back.

## Exit status

0 when any echo was answered. 1 when none was, or the name did not resolve, or no interface reaches
the address, or the stack failed. 2 for an option it does not know, a missing or extra operand, or
a count outside 1 to 1000.

## Examples

```
ping 10.0.2.2                    # four echoes
ping example.com --count 10      # ten, to a name's first address
```

## See also

`net(1)`, `lookup(1)`, `connect(1)`
