# tramex-merge

Merge a UE, a gNB and a core Amarisoft capture into one log that Tramex can open.

```sh
tramex-merge --ue ue.log --gnb gnb.log --mme mme.log --output merged.log [--ue-offset-ms N] [--mme-offset-ms N]
```

The gNB capture's header must describe its cell (PCI, ARFCN, numerology 0 or 1), and the UE
capture's header, when it describes one, must describe the same cell.

The UE clock offset is estimated from PHY rows both nodes logged. If no estimate can be trusted,
the merge stops, writes nothing, and asks for `--ue-offset-ms` (milliseconds added to UE
timestamps). A given offset always replaces the estimate.

The gNB capture keeps its own order. A PDSCH, PUSCH, PDCCH, PUCCH or PRACH that both the UE and the gNB
logged becomes one merged row: the gNB row, with `ue_line=` and the UE header fields the gNB lacks
or reports differently (`ue_<key>=`). Other UE and core rows are placed between gNB rows by
timestamp, each in its own order. Every row header is prefixed with the node that logged it and its
line in that capture, for example `UE line=7209 hfn=0 | 10:34:51.342 [PHY] …` (`hfn` is the SFN epoch).

What the merge did (anchors per channel, offsets and where they came from) is printed on stderr.
