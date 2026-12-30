select "status", count(*) as "requests", sum("amount") as "total_amount" from "purchase_requests" where "department" = $1 group by "status"
-- $1: item department
