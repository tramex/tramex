# tramex-merge

Merge a gNB Amarisoft capture with a UE capture, a core capture or both into one log that Tramex can open.

```sh
tramex-merge --gnb gnb.log [--ue ue.log] [--mme mme.log] [--output merged.log] [--ue-offset-ms N] [--mme-offset-ms N]
```

`--gnb` is required; `--ue` and `--mme` are optional, and without them the merged log has no rows of
that node. The output defaults to `merged.log` in the current directory and must not exist yet. An
offset flag needs its capture (`--ue-offset-ms` needs `--ue`).

The gNB capture's header must describe its cell (PCI, ARFCN, numerology 0 or 1), and the UE
capture's header, when it describes one, must describe the same cell.

The UE clock offset is estimated from PHY rows both the UE and the gNB logged, the core clock offset
from NGAP PDUs both the gNB and the core logged. If an estimate can't be trusted, the merge stops,
writes nothing, and asks for `--ue-offset-ms` or `--mme-offset-ms` (milliseconds added to that
capture's timestamps). A given offset always replaces the estimate.

The gNB capture keeps its own order. A PDSCH, PUSCH, PDCCH, PUCCH or PRACH that both the UE and the gNB
logged becomes one merged row: the gNB row, with `ue_line=` and the UE header fields the gNB lacks
or reports differently (`ue_<key>=`). So does an NGAP PDU both the gNB and the core logged with the
same payload (`mme_line=`, `mme_<key>=`). Other UE and core rows are placed between gNB rows by
timestamp, each in its own order. Every row header is prefixed with the node that logged it and its
line in that capture, for example `UE line=7209 hfn=0 | 10:34:51.342 [PHY] …` (`hfn` is the SFN epoch).

What the merge did (anchors per channel, offsets and where they came from) is printed on stderr.
