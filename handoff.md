# Handoff — wol-popup-secrets-to-ai

Aggiornato: 2026-12-11.

## Stato verificato

- Repository: https://github.com/WolCarlos/wol-popup-secrets-to-ai
- Versione pubblica corrente: **v0.2.2** (`67eb1a9`).
- Release: https://github.com/WolCarlos/wol-popup-secrets-to-ai/releases/tag/v0.2.2
- Asset pubblicati: **22**, tra binari Windows/Linux/macOS Intel/Apple Silicon, MCPB, checksum e bundle Sigstore.
- `main`: `2b6cd45`, allineata a `origin/main` e senza modifiche locali previste.
- CI più recente su `main`: **successo** (run `48554196785`).
- CI e Release di `v0.2.2`: **successo** (run `48550201369` e `48550201401`).

## Segnalazione ricevuta

La mail e l’immagine riguardano la **vecchia CI v0.2.1** (`a24124b`), run `48545506548`, non lo stato attuale:

- `test (ubuntu-latest)`: fallito;
- `browser`: fallito;
- `test (windows-latest)`: riuscito;
- `test (macos-latest)`: riuscito.

Cause già identificate nei log precedenti:

- inizializzazione del keyring Linux con `No default store has been set`;
- installazione delle dipendenze Playwright con `--with-deps`, che richiedeva pacchetti non disponibili in Ubuntu 26.

Correzioni già pubblicate in `v0.2.2`:

- uso diretto di `keyring_core::Entry` su Linux, evitando il `LazyLock` che conservava l’errore iniziale;
- fallback al kernel keyring quando Secret Service non è disponibile;
- nessuna generazione automatica di una nuova chiave durante la decifratura se quella originale manca;
- installazione dei browser CI senza `--with-deps`;
- release Cosign aggiornata al formato `.sigstore.json`;
- runner macOS aggiornati a `macos-15` e `macos-15-intel`.

**Non riaprire questi problemi come se fossero nuovi e non creare un’altra release per correggerli.**

## Cosa deve fare la prossima sessione

1. Leggere questo file e `progetto.md`, senza leggere o copiare file di credenziali.
2. Verificare lo stato locale e remoto:

   ```sh
   git status --short --branch
   "/c/Program Files/GitHub CLI/gh.exe" run list --workflow ci.yml --limit 5
   "/c/Program Files/GitHub CLI/gh.exe" run list --workflow release.yml --limit 5
   ```

3. Se le run più recenti sono verdi, comunicare che la segnalazione era riferita a CI precedenti e **fermarsi senza modificare il progetto**.
4. Se compare un nuovo fallimento, aprire il log specifico del job e correggere soltanto quello, senza riutilizzare le cause dei vecchi errori come ipotesi automatiche.
5. Se servono modifiche al codice, usare CodeGraph prima delle esplorazioni e `rust-docs-pp-cli` per la documentazione Rust. Prima di ogni commit verificare che nessun file di credenziali o materiale locale non correlato venga aggiunto.
6. Validare ogni modifica prima di pubblicarla:

   ```sh
   export PATH="/c/Users/carlo/.cargo/bin:$PATH"
   cargo fmt --all -- --check
   cargo clippy --all-targets -- -D warnings
   cargo test --all-targets
   cargo doc --no-deps
   npm ci
   npm audit --audit-level=high
   npm run test:browser
   ```

7. Dopo i test, committare e fare push. Creare una nuova patch release **solo se il codice è cambiato**, incrementando la versione e senza forzare tag esistenti.

## Note operative

- L’endpoint GitHub Notifications ha restituito `403 Resource not accessible by personal access token`; questo non impedisce la verifica diretta di workflow e log tramite `gh run list`, `gh run view` e `gh release view`.
- `main/` e `.reorg-analysis/` contengono materiale locale non correlato: restano esclusi solo in `.git/info/exclude` e non devono essere pubblicati.
- `AGENTS.md` e `progetto.md` restano locali e gitignored. `handoff.md` è invece pubblico intenzionalmente.
- Non riutilizzare vecchi URL dei popup: dopo la fine del processo o la scadenza va creata una nuova richiesta.
- Non trasferire chiavi del keyring tra macchine. Su una nuova macchina i secrets vanno reinseriti tramite popup.

## Prompt di avvio suggerito

```text
Leggi handoff.md e progetto.md. La segnalazione ricevuta riguarda la vecchia CI v0.2.1; v0.2.2 e l’ultima CI su main risultano già verdi. Verifica personalmente lo stato attuale con git e GitHub CLI, poi:
- se le run più recenti sono verdi, confermami che non serve alcuna modifica e fermati;
- se trovi nuovi fallimenti, leggi il log del job specifico, correggi solo quelli, esegui tutti i test previsti da handoff.md, poi committa e pubblica una patch release senza forzare tag esistenti.
Non riaprire i vecchi errori keyring, Cosign, runner macOS o Playwright come se fossero ancora attuali e non pubblicare file locali o credenziali.
```
