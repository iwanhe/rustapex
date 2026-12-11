select "id" from "purchase_requests" where "status" = $1 and "status" <> $2 and "amount" > $3 and "amount" >= $4 and "amount" < $5 and "amount" <= $6 and "urgent" = $7 and strpos(lower("title"::text), lower($8::text)) > 0 and "approved_at" is null and "created_at" is not null
-- $1: constant {"type":"text","value":"OPEN"}
-- $2: constant {"type":"text","value":"CANCELLED"}
-- $3: constant {"type":"int","value":100}
-- $4: constant {"type":"decimal","value":"100.5"}
-- $5: constant {"type":"decimal","value":"1000000.0"}
-- $6: item min_amount
-- $7: constant {"type":"bool","value":true}
-- $8: item search
