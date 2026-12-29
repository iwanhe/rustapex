# Data-model migrations

Plain SQL, run once each by `rustapex app deploy`, in the order of their number:
`0001_create_orders.sql`, `0002_add_status.sql`, … Never edit a script once it has been deployed;
add a new one. Rollbacks restore metadata only, so change the model expand/contract: add,
backfill and switch in one version, drop in a later one. Reference rows go in `../seed/`.
