# ariadne-graph

The npm package of [Ariadne](https://github.com/rembrandtreyes/ariadne): a
call graph of your repository for coding agents, as one local binary.

```bash
npx ariadne-graph install
```

run in a repository, sets up the coding agents on your machine and builds
the index. The package downloads the release binary for your platform when
it is installed and checks it against the release's checksums; nothing else
is fetched and nothing is sent anywhere.

The command is `ariadne`: `npx ariadne-graph --help` lists what it does.
