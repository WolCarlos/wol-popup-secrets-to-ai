# wol-popup-secrets-to-ai

[English](README.md) | **Italiano**

CLI locale scritta in Rust, skill per coding agent e server MCP opzionale che consentono a un agente AI di **richiedere i secrets di un progetto senza riceverne i valori**. L'utente inserisce le credenziali in un popup browser raggiungibile solo tramite loopback; l'agente riceve esclusivamente nomi e metadati della richiesta e può iniettare i valori salvati nei comandi affidabili come variabili d'ambiente.

## Quickstart per agenti AI: inizia da qui

Un coding agent AI che riceve soltanto l'URL di questa repository ha a disposizione tutte le informazioni necessarie per installare e configurare lo strumento. Sostituisci `<TARGET_PROJECT>` con il percorso assoluto del progetto dell'utente. Non utilizzare la repository dello strumento come progetto di destinazione.

### 1. Installa la CLI

Prerequisiti: Git e Rust 1.88 o successivo. Se necessario, installa Rust da https://rustup.rs/ e poi riavvia il terminale.

Clona la repository e installa:

```sh
git clone https://github.com/WolCarlos/wol-popup-secrets-to-ai
cd wol-popup-secrets-to-ai
cargo install --path . --locked
```

In alternativa, installa l'eseguibile direttamente da Git senza clonare la repository:

```sh
cargo install --git https://github.com/WolCarlos/wol-popup-secrets-to-ai --locked
```

Verifica l'installazione:

```sh
wol-popup-secrets-to-ai --version
```

Se il comando non viene trovato, aggiungi la directory `bin` di Cargo al `PATH`: `$HOME/.cargo/bin` su Linux/macOS oppure `%USERPROFILE%\.cargo\bin` su Windows. Dopo aver modificato `PATH`, riavvia l'harness.

### 2. Inizializza il progetto di destinazione

```sh
wol-popup-secrets-to-ai init --project <TARGET_PROJECT>
```

Questo comando crea `.wol-popup-secrets-to-ai/` e aggiunge `/.wol-popup-secrets-to-ai/` al `.gitignore` del progetto di destinazione. Un secondo file di esclusione all'interno della directory offre una protezione aggiuntiva.

Prima di salvare credenziali reali, verifica l'esclusione:

```sh
cd <TARGET_PROJECT>
git check-ignore .wol-popup-secrets-to-ai/secrets.json
```

Il comando deve stampare il percorso escluso. Non proseguire se ciò non avviene.

### 3. Fornisci all'agente istruzioni operative precise

Aggiungi l'intero contenuto di [`AGENTS.template.md`](AGENTS.template.md) al file `AGENTS.md` del progetto di destinazione. Se il file non esiste, copia il template come `AGENTS.md`. **Non sovrascrivere le istruzioni già presenti nel progetto.**

Queste istruzioni indicano all'agente quando richiedere le credenziali, come riprendere una richiesta e come eseguire i comandi senza leggere i valori dei secrets.

### 4. Installa la skill, se supportata

La repository include una skill essenziale in `.agents/skills/wol-popup-secrets-to-ai/SKILL.md`. Copia l'intera cartella `wol-popup-secrets-to-ai` nella directory `.agents/skills/` del progetto di destinazione oppure nella directory delle skills documentata dall'harness.

La skill utilizza la CLI bloccante e non richiede MCP. Se l'harness non supporta le skill, sono sufficienti le istruzioni in `AGENTS.md` e la CLI.

### 5. Configura MCP, facoltativamente

MCP aggiunge il rilevamento standard degli strumenti, le richieste asincrone, il recupero dello stato e le notifiche di completamento. È opzionale.

Esegui un server per ogni progetto di destinazione utilizzando questa configurazione stdio generica:

```json
{
  "mcpServers": {
    "wol-popup-secrets": {
      "command": "wol-popup-secrets-to-ai",
      "args": ["--language", "it", "mcp", "--project", "<TARGET_PROJECT>"]
    }
  }
}
```

Adatta la struttura esterna alla configurazione MCP documentata dall'harness, quindi riavvia o riconnetti l'harness. Su Windows, se necessario utilizza il percorso completo dell'eseguibile ed esegui l'escape delle barre rovesciate nel JSON, per esempio `C:\\Users\\me\\.cargo\\bin\\wol-popup-secrets-to-ai.exe`.

Il server deve essere eseguito sulla stessa macchina del browser dell'utente. È uno strumento di sviluppo locale, non un servizio remoto multiutente per la gestione dei secrets.

### 6. Verifica la configurazione

Elenca i nomi salvati senza esporre i valori:

```sh
wol-popup-secrets-to-ai list --project <TARGET_PROJECT>
```

Richiedi credenziali finte per un test end-to-end:

```sh
wol-popup-secrets-to-ai --language it request \
  --project <TARGET_PROJECT> \
  --name DEMO_API_KEY \
  --reason "Test locale della configurazione; inserisci un valore finto"
```

Il browser deve aprire un modulo locale. Dopo l'invio, il comando deve restituire `status: "ready"` e il nome `DEMO_API_KEY`, mai il valore inserito. Al termine, rimuovi il valore di test:

```sh
wol-popup-secrets-to-ai remove --project <TARGET_PROJECT> --name DEMO_API_KEY
```

## Uso quotidiano

### CLI

Richiedi uno o più secrets e attendi:

```sh
wol-popup-secrets-to-ai --language it request \
  --project <TARGET_PROJECT> \
  --name OPENAI_API_KEY \
  --name ORGANIZATION_ID \
  --reason "Esegui i test di integrazione del provider"
```

Esegui un comando affidabile con le variabili d'ambiente iniettate:

```sh
wol-popup-secrets-to-ai run \
  --project <TARGET_PROJECT> \
  --name OPENAI_API_KEY \
  -- cargo test --test provider_integration
```

L'eseguibile riceve `OPENAI_API_KEY` nel proprio ambiente. Le occorrenze dirette dei valori salvati vengono oscurate dallo stdout e dallo stderr catturati.

### Strumenti MCP

| Strumento | Funzione |
| --- | --- |
| `request_secrets` | Raccoglie uno o più valori tramite il popup locale |
| `wait_for_secrets` | Attende o controlla una richiesta senza leggere i valori |
| `list_secret_requests` | Elenca metadati e stati delle richieste |
| `list_secrets` | Elenca esclusivamente i nomi salvati |
| `run_with_secrets` | Inietta i nomi selezionati nell'ambiente di un eseguibile affidabile |

Esempio di richiesta bloccante:

```json
{
  "fields": [
    {"name": "OPENAI_API_KEY", "description": "Utilizzata dai test di integrazione"},
    {"name": "ORGANIZATION_ID", "description": "Organizzazione del provider"}
  ],
  "reason": "Esegui i test di integrazione del provider",
  "wait": true,
  "timeout_seconds": 600,
  "language": "it"
}
```

Al primo utilizzo sono richiesti tutti i valori. Per un secret esistente, un campo vuoto conserva il valore attuale.

Per la raccolta asincrona, imposta `wait: false`, conserva il `request_id` restituito e prosegui con altre attività. Il completamento genera un evento MCP `notifications/message` con `event: "secrets_ready"`; annullamento ed errore generano rispettivamente `secrets_cancelled` e `secrets_failed`.

La gestione delle notifiche MCP dipende dal client: un server non può obbligare ogni harness ad accodare un prompt per il modello. Il meccanismo di ripresa portabile è `wait_for_secrets` con il `request_id`. `list_secret_requests` recupera gli ID e gli stati delle richieste in sospeso.

Esempio di esecuzione di un comando:

```json
{
  "names": ["OPENAI_API_KEY"],
  "program": "cargo",
  "args": ["test", "--test", "provider_integration"],
  "cwd": "crates/provider",
  "timeout_seconds": 600
}
```

`run_with_secrets` richiama direttamente un eseguibile, non una stringa di comando shell. La directory di lavoro è la root del progetto di destinazione oppure una sua sottodirectory verificata.

## Lingue

Il popup supporta italiano (`it`), inglese (`en`) e spagnolo (`es`). Imposta la lingua predefinita della CLI o del server MCP con `--language`, oppure sostituiscila per singola richiesta MCP con il campo `language`. La skill e il template per `AGENTS.md` selezionano la lingua in base alla conversazione.

## Garanzie e limiti di sicurezza

- I valori dei secrets vengono inviati direttamente a un server associato a `127.0.0.1`; non compaiono nei risultati della CLI o di MCP.
- Non esiste intenzionalmente alcun comando o strumento `get_secret`.
- I valori vengono salvati in `.wol-popup-secrets-to-ai/secrets.json` all'interno del progetto di destinazione.
- Le scritture sono atomiche e protette da un lock tra processi. Su Unix i file utilizzano i permessi `0600` e la directory `0700`. Su Windows si applicano le normali ACL della directory del progetto.
- Il popup convalida `Host`, gestisce le varianti dell'origine nei browser, rifiuta le richieste cross-site, utilizza un URL casuale non indovinabile, disabilita la cache e invia una Content Security Policy restrittiva.
- La chiusura del server MCP elimina i popup in sospeso, non i secrets salvati.
- Il timeout di attesa non annulla il popup; utilizza il relativo pulsante Annulla.
- Sono accettati al massimo 32 campi e 64 KiB per valore.

**L'archivio è in chiaro quando è salvato su disco.** L'esclusione da Git non equivale alla cifratura. Proteggi la directory del progetto e non sincronizzarla in posizioni non affidabili.

**Un processo figlio può sempre rivelare, trasformare o esfiltrare il proprio ambiente.** Esegui esclusivamente comandi affidabili. L'oscuramento dell'output previene la divulgazione accidentale diretta; non costituisce un confine di sicurezza contro codice malevolo.

Non inserire mai credenziali nei motivi dei popup, nelle descrizioni, negli argomenti dei comandi, nel codice sorgente, nei log, nei commit o nella documentazione.

## Risoluzione dei problemi

- **Il browser non si apre:** apri manualmente l'URL loopback restituito. Contiene un token di autorizzazione della richiesta, non il valore di un secret.
- **La richiesta è scaduta:** il popup resta in sospeso. Completalo e richiama `wait_for_secrets` tramite MCP, oppure avvia una nuova richiesta CLI dopo la conclusione di quella precedente.
- **Gli strumenti MCP non compaiono:** verifica il percorso dell'eseguibile, riavvia l'harness e controlla i relativi log MCP. Il flusso tramite CLI resta disponibile.
- **I secrets potrebbero essere tracciati:** interrompi l'operazione ed esegui il comando `git check-ignore` indicato nella sezione di configurazione. Non committare la directory di archiviazione.
- **Browser remoto o ambiente headless:** utilizza un port-forward locale soltanto se ne comprendi le implicazioni di esposizione. La configurazione prevista esegue lo strumento e il browser sulla stessa workstation.

## Sviluppo

```sh
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --all-targets
cargo doc --no-deps
```

La CI verifica formattazione, Clippy e test su Linux, Windows e macOS.

## Licenza

MIT
