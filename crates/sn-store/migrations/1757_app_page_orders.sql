CREATE TABLE app_page_orders (
    order_id bigint PRIMARY KEY REFERENCES orders (id) ON DELETE CASCADE,
    subscription_id bigint NOT NULL REFERENCES subscriptions (id) ON DELETE CASCADE,
    request text NOT NULL
);

CREATE INDEX app_page_orders_request_idx ON app_page_orders (subscription_id, request);
