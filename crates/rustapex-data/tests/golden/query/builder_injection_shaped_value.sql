select "id" from "purchase_requests" where strpos(lower("title"::text), lower($1::text)) > 0
-- $1: constant {"type":"text","value":"x'); drop table purchase_requests; --"}
