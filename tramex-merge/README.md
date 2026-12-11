# tramex-merge

Merge a UE, a gNB and a core Amarisoft capture into one log that Tramex can open.

```sh
tramex-merge --ue ue.log --gnb gnb.log --mme mme.log --output merged.log [--ue-offset-ms N] [--mme-offset-ms N]
```

The gNB capture keeps its own order; UE and core rows are placed between gNB rows by timestamp
(plus the given offsets), each in its own order. Every row header is prefixed with the node that
logged it and its line in that capture, for example `UE line=7209 | 10:34:51.342 [PHY] …`.
