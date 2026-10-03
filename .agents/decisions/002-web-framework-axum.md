# ADR-002: Web framework -- Axum
Chosen over Actix-web for tighter tokio/tower integration (needed for
streaming middleware and range-request handling) and a smaller macro
surface area to reason about. Revisit only via a new ADR, not ad hoc
inside a task.
