# Example plugin: notifications

An action plugin (E12-001, [ADR-0039](../../../docs/adr/0039-action-plugins-over-http.md)) that
sends a WhatsApp message or an email when a page is saved. `plugin.yaml` is its manifest;
`receiver.mjs` is its endpoint, which checks each request's signature and prints the message
(replace `deliver` with a call to your WhatsApp Business or email provider).

It declares `outbound_http` and `item_values` and nothing else, so it receives the inputs a page
binds and never learns who submitted the page.

## Try it

```bash
# 1. Install it (needs a token with plugins:manage, ADMIN). The secret is printed once.
rustapex plugin install examples/plugins/notify/plugin.yaml \
  --endpoint http://127.0.0.1:8090/rustapex --grant outbound_http --grant item_values

# 2. Start the endpoint with that secret. The server must allow the private host:
#    RUSTAPEX_OUTBOUND_PRIVATE_HOSTS=127.0.0.1 (development only).
PLUGIN_SECRET=whsec_... node examples/plugins/notify/receiver.mjs
```

3. Call it from a page (metadata schema 1.7). A `plugin` step runs in a `submit` action, after the
   record is saved, and only when the action's condition holds:

```yaml
actions:
  - id: welcome_message
    event: submit
    target: phone
    condition: { operator: is_not_null }
    execute:
      - type: plugin
        plugin: example.notify
        action: send_whatsapp
        inputs:
          to: { bind: P10_PHONE }          # a page item: needs `item_values`
          text: { value: Thank you, your request was saved. }
```

Publishing checks that the plugin is installed and enabled, that it has the action and takes
these inputs, and that it was granted what the bound inputs need. `rustapex plugin invocations
example.notify` shows each request and its result.
