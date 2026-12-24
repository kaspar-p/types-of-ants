# Rotating TLS Certs

ant-gateway serves one certificate for every name: `typesofants.org`,
`*.typesofants.org` and `*.beta.typesofants.org`. It reaches the gateway as the
`tls_cert` and `tls_key` secrets. There's one gateway, prod's, for every
environment: beta's names reach it too.

With `ant-zookeeper` running, request the certificate for the environment whose
gateway uses it:

```bash
curl \
  -X POST \
  -H 'Content-Type: application/json' \
  -d '{"domains": ["typesofants.org", "*.typesofants.org", "*.beta.typesofants.org"], "environments": ["prod"]}' \
  http://localhost:3235/cert/cert
```

Don't repeat it often: Let's Encrypt allows 5 identical certificates a week.
ant-zookeeper answers the DNS challenge through Cloudflare, then writes the
certificate and key, encrypted, to `secrets-db/{env}/tls_cert.secret.age` and
`tls_key.secret.age` for each environment. Its hourly renewal does the same for
the environments `services.json` runs ant-gateway in. acme-lib also keeps its
own copy, and the ACME account's key, in `certs-db/`, each file encrypted to the
same identity as `{name}.age` (`src/certs.rs`). Plaintext files from before
that are encrypted by `projects/ant-zookeeper/scripts/encrypt-certs-db.sh`.

Then install it the regular way, the deploy pushes the new secrets and restarts
the gateway with them:

```bash
ah deploy ant-gateway
```
