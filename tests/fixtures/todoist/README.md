# Todoist fixtures

Response bodies from Todoist's v1 API that the tests and `FakeClient` serve. None of these is a captured response yet: I built each `HYPOTHETICAL_*` file from the v1 docs and `openapi.json`, with fictional names, ids and addresses, and I replace it with a real capture when I record one.

`openapi-map.json` names the schema in Todoist's OpenAPI spec that each part of a fixture stands for, and why the others are left out; `tests/openapi.rs` checks them against it.
