# wol-popup-secrets-to-ai

[English](README.md) | **Italiano**

CLI locale scritta in Rust, skill per coding agent e server MCP opzionale che consentono a un agente AI di **richiedere i secrets di un progetto senza riceverne i valori**. L'utente inserisce le credenziali in un popup browser accessibile solo tramite loopback; l'agente riceve esclusivamente nomi e metadati della richiesta. I comandi approvati ricevono i secrets come variabili d'ambiente.

La versione 0.2 include URL elicitation nativa MCP `2026-07-28`, archiviazione cifrata, comandi di gestione del ciclo di vita, installer nativi, bundle MCPB, test con browser reali e release firmate.

## Quickstart per agenti AI

Un agente che riceve soltanto l'URL di questa repository può installare e configurare tutto. Sostituisci `<TARGET_PROJECT>` con il percorso assoluto del **progetto dell'utente**, non con quello della repository dello strumento.

### 1. Installa senza Rust

Linux/macOS:

```sh
curl -fsSL https://raw.githubusercontent.com/WolCarlos/wol-popup-secrets-to-ai/main/scripts/install.sh | sh
```

Windows PowerShell:

```powershell
irm https://raw.githubusercontent.com/WolCarlos/wol-popup-secrets-to-ai/main/scripts/install.ps1 | iex
```

Gli installer scaricano il binario nativo corrispondente, verificano SHA-256 prima dell'estrazione e controllano la firma Cosign quando `cosign` è installato. Non richiedono Node, Python o Rust.

Verifica:

```sh
wol-popup-secrets-to-ai --version
```

Se il comando non viene trovato, riavvia il terminale oppure aggiungi al `PATH` la directory indicata dall'installer.

### 2. Configura il progetto di destinazione

```sh
wol-popup-secrets-to-ai --language auto setup \
  --project <TARGET_PROJECT> \
  --with-skill \
  --with-mcp
```

`setup` esegue una configurazione idempotente:

- crea `.wol-popup-secrets-to-ai/` e le relative esclusioni Git;
- inserisce un blocco delimitato da marcatori in `AGENTS.md`, preservando le altre istruzioni;
- installa la skill del progetto quando è presente `--with-skill`;
- scrive `.mcp.json` quando è presente `--with-mcp`, preservando gli altri server MCP e creando backup datati;
- incorpora il percorso dell'eseguibile corrente e la lingua selezionata.

Usa `--with-mcp percorso/config.json` per un file MCP diverso. L'opzione utilizza `.mcp.json` nel progetto di destinazione come valore predefinito. Adatta il file all'harness se utilizza un'altra posizione, quindi riavvia l'harness.

### 3. Verifica l'installazione

```sh
wol-popup-secrets-to-ai doctor --project <TARGET_PROJECT> --mcp-config <TARGET_PROJECT>/.mcp.json
git -C <TARGET_PROJECT> check-ignore .wol-popup-secrets-to-ai/secrets.json
```

`doctor` controlla progetto, decifratura tramite keyring, formato cifrato, regole Git, `AGENTS.md`, skill, programmi approvati e configurazione MCP opzionale. `git check-ignore` deve stampare il percorso escluso.

### 4. Esegui un test con credenziali finte

```sh
wol-popup-secrets-to-ai --language auto request \
  --project <TARGET_PROJECT> \
  --name DEMO_API_KEY \
  --reason "SOLO TEST: inserisci un valore finto"
```

Il browser deve mostrare il popup locale. Dopo l'invio, la CLI restituisce `status: "ready"` e soltanto il nome. Rimuovi il valore finto:

```sh
wol-popup-secrets-to-ai remove --project <TARGET_PROJECT> --name DEMO_API_KEY
```

## Modalità alternative di installazione

### Cargo

Rust 1.88 o successivo è necessario soltanto per compilare dai sorgenti:

```sh
cargo install --git https://github.com/WolCarlos/wol-popup-secrets-to-ai --locked
```

### MCPB

Ogni release include bundle `.mcpb` specifici per Windows, macOS e Linux. Installa il bundle corrispondente in un host desktop compatibile e seleziona la root del progetto. MCPB utilizza lo stesso binario nativo e gli stessi strumenti stdio; non fornisce una sandbox, quindi la convalida dei percorsi e l'approvazione dei comandi restano obbligatorie.

### Integrità delle release

Le release includono:

- archivi nativi e bundle MCPB;
- `SHA256SUMS`;
- bundle `.sigstore.json` Cosign con firme e certificati;
- attestazioni di provenienza della build;
- file SHA-256 aggiuntivi generati dai job di build.

Verifica gli asset Cosign con identità `https://github.com/WolCarlos/wol-popup-secrets-to-ai/` e issuer OIDC `https://token.actions.githubusercontent.com`.

## Uso quotidiano della CLI

### Richiedi secrets

Campi obbligatori:

```sh
wol-popup-secrets-to-ai --language auto request \
  --project <TARGET_PROJECT> \
  --name OPENAI_API_KEY \
  --name ORGANIZATION_ID \
  --reason "Esegui i test di integrazione del provider"
```

Campi facoltativi e multilinea:

```sh
wol-popup-secrets-to-ai request \
  --project <TARGET_PROJECT> \
  --name REQUIRED_TOKEN \
  --optional-name OPTIONAL_TOKEN \
  --multiline-name PRIVATE_CERT \
  --reason "Aggiungi le credenziali del provider"
```

Anche i campi MCP accettano `required: false` e `multiline: true`.

Il popup supporta italiano, inglese e spagnolo. `--language auto` segue `Accept-Language` del browser; `it`, `en` ed `es` forzano una lingua. I valori possono essere visualizzati con il controllo locale Mostra/Nascondi. I campi multilinea supportano certificati e chiavi PEM.

### Importa un `.env` locale

Usa il campo **Importa .env** del popup. Il server locale legge direttamente il file; l'agente non riceve contenuti o valori. I file devono avere dimensione massima di 1 MiB e contenere al massimo 32 voci valide. Le importazioni sostituiscono i valori esistenti soltanto dopo conferma esplicita.

### Approva ed esegui comandi

Nessun eseguibile è approvato come impostazione predefinita. L'utente deve eseguire esplicitamente:

```sh
wol-popup-secrets-to-ai approve-command \
  --project <TARGET_PROJECT> \
  --program cargo
```

Poi esegui soltanto quel programma affidabile:

```sh
wol-popup-secrets-to-ai run \
  --project <TARGET_PROJECT> \
  --name OPENAI_API_KEY \
  -- cargo test --test provider_integration
```

I programmi devono essere nomi di eseguibili senza percorso. Le occorrenze dirette, base64 e URL-encoded vengono oscurate dall'output catturato. Un processo figlio può comunque trasformare o esfiltrare il proprio ambiente: l'oscuramento non è un confine contro codice malevolo.

### Elenca, rimuovi e aggiorna

```sh
wol-popup-secrets-to-ai list --project <TARGET_PROJECT>
wol-popup-secrets-to-ai remove --project <TARGET_PROJECT> --name OPENAI_API_KEY
wol-popup-secrets-to-ai update --project <TARGET_PROJECT> --with-skill --with-mcp
wol-popup-secrets-to-ai uninstall --project <TARGET_PROJECT> --mcp-config <TARGET_PROJECT>/.mcp.json
```

`update` aggiorna istruzioni, skill e impostazioni MCP gestite. Esegui nuovamente l'installer della piattaforma per aggiornare il binario. `uninstall` conserva i secrets salvati a meno che non venga indicato esplicitamente `--delete-secrets` e stampa il comando per rimuovere il binario.

## MCP 2026-07-28 e compatibilità

Strumenti:

| Strumento | Funzione |
| --- | --- |
| `request_secrets` | URL elicitation nativa o richiesta popup compatibile |
| `wait_for_secrets` | Attende o controlla una richiesta senza leggere i valori |
| `list_secret_requests` | Elenca ID, stati e nomi delle richieste |
| `list_secrets` | Elenca soltanto i nomi salvati |
| `run_with_secrets` | Esegue un programma approvato con i secrets selezionati |

Gli strumenti forniscono schemi di output e `structuredContent`.

Con un client che negozia `2026-07-28` e dichiara URL elicitation, `request_secrets` restituisce un `InputRequiredResult` contenente soltanto un URL loopback e un ID casuale opaco della richiesta. Il client raccoglie il consenso e ripete la chiamata; i valori dei secrets non attraversano MCP. Le chiamate sincrone attendono durante il retry; quelle asincrone restituiscono lo stato corrente e usano successivamente `wait_for_secrets`.

I client precedenti utilizzano il popup compatibile. Gli eventi opzionali `notifications/message` sono `secrets_ready`, `secrets_cancelled` e `secrets_failed`. L'inoltro delle notifiche dipende dall'harness, quindi il meccanismo di ripresa portabile resta `wait_for_secrets`.

Esempio di argomenti:

```json
{
  "fields": [
    {"name": "OPENAI_API_KEY", "description": "Test del provider", "required": true},
    {"name": "PRIVATE_CERT", "description": "PEM facoltativo", "required": false, "multiline": true}
  ],
  "reason": "Esegui i test di integrazione del provider",
  "wait": false,
  "timeout_seconds": 600,
  "language": "auto"
}
```

## Archiviazione e sicurezza

- Il file del progetto è `.wol-popup-secrets-to-ai/secrets.json` e contiene soltanto ciphertext AES-256-GCM e un nonce univoco.
- Una chiave master casuale diversa per progetto viene creata nel keyring del sistema operativo. Windows usa Gestione credenziali, macOS Keychain e Linux Secret Service o il keyring del kernel, secondo l'host.
- Il percorso del progetto è legato ai dati autenticati dalla cifratura, impedendo la sostituzione del file tra progetti.
- I vecchi file in chiaro vengono letti per compatibilità e migrati al primo salvataggio riuscito.
- Le scritture sono atomiche e protette da lock tra processi. Unix usa `0700` per la directory e `0600` per i file; Windows applica un ACL riservato all'utente.
- Non esiste intenzionalmente alcun comando o strumento `get_secret`, né un comando per leggere il keyring.
- Gli URL dei popup sono casuali, associati a `127.0.0.1`, protetti da controlli Host/origin e Fetch Metadata, header no-store e CSP restrittiva. Gli URL aperti automaticamente non vengono restituiti all'agente.
- I valori esistenti richiedono conferma esplicita prima della sostituzione. Le richieste scadono dopo 15 minuti e mostrano una pagina leggibile `410 Gone`.
- Gli URL dei popup smettono di funzionare quando il processo termina; apri una nuova richiesta invece di riutilizzare una vecchia scheda.

Il file cifrato resta sensibile e deve rimanere escluso da Git. Un utente o processo con accesso sia al keyring sia al ciphertext può decifrare i secrets. Approva soltanto comandi affidabili e proteggi l'account utente.

## Risoluzione dei problemi

- **Comando non trovato:** riavvia il terminale e verifica che la directory dell'installer sia nel `PATH`.
- **Il popup non si apre:** usa l'URL loopback restituito soltanto in una richiesta esplicitamente non aprente; non riutilizzare schede scadute.
- **Programma non approvato:** chiedi all'utente di eseguire `approve-command`; non approvarlo al suo posto.
- **Keyring non disponibile:** installa o sblocca il secret service dell'host oppure utilizza una sessione desktop supportata. Non aggirarlo con file in chiaro.
- **Vecchio formato in chiaro rilevato:** salva o importa un valore per migrare, quindi esegui `doctor`.
- **Strumenti MCP mancanti:** verifica percorso dell'eseguibile e supporto del protocollo, quindi riavvia l'harness. La CLI resta disponibile.
- **I secrets potrebbero essere tracciati:** fermati ed esegui subito la verifica `git check-ignore`.

## Sviluppo e verifica

```sh
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --all-targets
cargo doc --no-deps
npm ci
npm audit --audit-level=high
npx playwright install chromium firefox
npm run test:browser
```

I test Rust coprono flussi MCP legacy e nativi, cifratura, ciclo di vita di setup e comportamento del popup. Playwright esercita Chromium e Firefox reali, inclusi campi multilinea, controlli di visualizzazione, import `.env` e conferma della sostituzione. I workflow di release compilano quattro target nativi, validano ogni manifest MCPB e firmano gli artefatti.

## Licenza

MIT
