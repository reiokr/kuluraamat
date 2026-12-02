# Kuluraamat

Isiklik kuluraamat: impordib panga kuu väljavõtte CSV-na ja näitab kuu
**tulusid**, **kulusid** ja **liikumisi**. Põhivaade on analüüs — tehinguteni
jõuad kategooriale klõpsates.

Andmed ei liigu kuhugi — kogu töö käib sinu masinas.

Kood on kahes kihis: `kuluraamat/` on Pythoni versioon (praegune
vaikekäivitus) ja `crates/` on Rusti port, mis kasutab **sama API-t, sama
veebivaadet ja samu SQLite-faile**. Mõlemad saavad avada sama andmekausta.

**Litsents:** GNU AGPL-3.0. Kood on avalik, et igaüks saaks seda ise
kasutada ja auditeerida; kui pakud sellest muudetud versiooni võrguteenusena,
pead ka selle lähtekoodi avalikustama.

## Laadi installer

Viimane release: **https://github.com/reiokr/kuluraamat/releases/latest**

- **Windows:** `Kuluraamat_0.1.2_x64-setup.exe` või `.msi`
- **macOS (Apple Silicon):** `Kuluraamat_0.1.2_aarch64.dmg`
- **Linux:** `.deb`, `.rpm` või `.AppImage`

Installerid on allkirjastamata. Windowsis võib SmartScreen hoiatada
(„More info → Run anyway”); macOS-is ava esimest korda paremklõpsuga →
**Open**.

## Käivitamine

```bash
git clone https://github.com/reiokr/kuluraamat.git kuluraamat
cd kuluraamat
./run.sh
```

Ava `http://127.0.0.1:8765`. Esimesel korral loob `run.sh` virtuaalkeskkonna
(`.venv`) ja paigaldab sõltuvused.

Nõuded: Python 3.11+ ja `python3-venv`. Windowsis kasuta samu samme
PowerShellis:

```powershell
python -m venv .venv
.venv\Scripts\pip install -r requirements.txt
.venv\Scripts\python -m kuluraamat serve
```

### Rust server

Rust-version (`crates/core` + `crates/server`) annab **ühe binaari**, mis
serveerib sama veebivaadet ja töötab samade andmetega:

```bash
cargo build --release -p kuluraamat-server
./target/release/kuluraamat-server --port 8765
```

Andmekaust on vaikimisi `~/.local/share/kuluraamat`. Teine kaust:

```bash
./target/release/kuluraamat-server --data-dir ./minu-andmed --port 9000
```

Rusti eeldus: Rust 1.85+ ja C-kompilaator (SQLite on binaari sisse
kompileeritud, süsteemset SQLite'i ei ole vaja).

### Tauri töölauarakendus

Tauri kest käivitab sama axum-serveri taustal ja avab selle aknas:

```bash
cargo run -p kuluraamat-desktop
```

Andmed on samas kohas (`~/.local/share/kuluraamat`), seega Pythoni ja
Rusti versioon näevad sama raamatut. Aken on mõeldud igapäevaseks
kasutamiseks; aruande aknas on nupp **„Ava brauseris“**, mis avab
prinditava aruande süsteemi brauseris — printimine ja PDF-iks salvestamine
jäävad täpselt samaks nagu varem.

Installerid ehitatakse GitHubi Release'i workflow'ga (`.github/workflows/release.yml`).

Andmed: `~/.local/share/kuluraamat/`

```
profiles.json        profiilide register
mina.sqlite3         iga profiili oma andmebaas
attachments/         tšekid ja dokumendid (pildid, PDF-id)
```

Varundus = kopeeri kogu see kaust.

Valikud:

```bash
./run.sh --port 9000               # teine port
./run.sh --data-dir ./minu-andmed  # teine andmekaust
```

## Kuidas vaade töötab

- **Kaks lehekülge** — tulud vasakul, kulud paremal, iga kategooria oma real.
- **Kategooriale klõps** avab sahtli: kategooria kogusumma, kaupmeeste
  jaotus ja kõik selle kategooria tehingud. Reale klõpsates näed
  arhiveerimistunnust, selgitust ja seda, millise reegliga kategooria tekkis.
- **Saldo veeris** näitab kolme selget rida: algsaldo, lõppsaldo ja muutus.
  Muutus = lõppsaldo − algsaldo, valem on veerises ka kirjas.
- **Liikumised on klikitavad** — ülekanne või säästmine avab sahtlis oma
  tehingud, samamoodi nagu kategooria rida.
- **Kõik tehingud** on sahtlis, mitte pideva nimekirjana lehel.
- **Lisa kanne** — sularaha või muu kulu/tulu, mida pangaväljavõttel ei ole.
  Käsitsi kantud rida on sahtlis messingi täpiga ja seda saab kustutada.
  Pangasaldo jääb pangasaldoks: veeris näitab eraldi „käsitsi −12,50“.
- **Aruanne** — vali kategooriad (nt Toidukaubad ja Kütus) ja saa
  prinditav väljavõte: kokkuvõte + tehingud kategooriate kaupa.
- **Ekspordi CSV** — kuu tehingud koos kategooriatega, UTF-8 BOM-iga, et
  Excel avaks õigesti.
- **Kategoriseerimata** read on eraldi reana „Kategoriseerimata“ — need ei
  kao summadest vaikselt, vaid on nähtavad ja klõpsatavad.
- **Viimased kuud** — tulude ja kulude tulbad kuude kaupa, keskmine kulu ja
  tulu. Tulba peale klõpsates vahetub kuu.
- **Eelarve** — kulu kategooriate kuueelarved. Riba näitab täitumist:
  roheline kuni 80%, messing 80–100%, punane üle. Ületatud summa on kohe
  näha nii eelarve ribal kui kategooria sahtlis.
- **Info** — rakendusesisene juhend: impordi pangaformaat, automaatne
  kategoriseerimine, eestkoste loogika, andmete varundus ja tõrkeotsing.
- **Kuu märkus** arvutab, kui suure osa kuludest tulud katsid ja milline oli
  suurim kulu. Kui eelmine kuu on olemas, näitab veeris ka kulude muutust.

## Eelarved

„Seaded“ dialoogis saab igale **kulu**kategooriale määrata kuueelarve.
Tühi väli või 0 kustutab eelarve. Eelarve kehtib igale kuule ja igale
profiilile eraldi.

Kuuvaates näitab eelarve riba kasutust ja järelejäänud summat; üle 100%
läheb riba punaseks ja näitab „ületatud X“. Kategooria sahtlis on sama
info kategooria summa all.

## Kategooriad

„Seaded“ dialoogis saab kategooriaid **luua**, **ümber nimetada** (kirjuta uus
nimi ja vajuta Tab) ja **liita** (vali all „Liida“ kaks kategooriat). Uuel
kategoorial vali tüüp: kulu, tulu, ülekanne või säästmine.

Sama saab teha ka tehingu juurest: iga kategooriavaliku lõpus on
**„＋ Uus kategooria…“**. See avab väikese dialoogi ja määrab loodud
kategooria kohe sellele tehingule. Kui sobivat kategooriat ei ole, ei pea
seadetesse minema.

Liitmisel liiguvad kõik tehingud, eelarved ja õpitud reeglid sihtkategooria
alla; eelarved liidetakse kokku. Liita saab ainult sama tüüpi kategooriaid
(kulu kuluks, tulu tuluks).

Kategooriad elavad andmebaasis, mitte koodis. Kui nimetad kategooria ümber,
jääb vana nimi **aliaseks**: koodis olevad seemnereeglid (nt „selver“ →
Toidukaubad) töötavad edasi ja suunatakse automaatselt uue nime alla.

**Kategooriad on leibkonna ühised.** Kui lood, nimetad ümber või liidad
kategooria ühes profiilis, tehakse sama muudatus kõikides profiilides —
nii ei jää „Ravimid“ ühe profiili lõksu.

## Eestkoste

Seaded → Eestkoste: leibkonnaliikmete arv, eestkostetava profiil,
**aruandeperioodi algus**, **pereliikmete nimed** ja kategooriate
jagamistüübid. Periood on vaikimisi **11.11 – järgmise aasta 10.11**; selle
saab seadetes muuta.

**Pereliikmete nimed** on komadega eraldatud loend. Nende inimeste
ülekanded loetakse pereliikme ülekandeks, mitte tuluks ega kuluks. Nimed
hoitakse ainult sinu masinas (`settings.json` ja profiili andmebaasi
meta-tabel), mitte koodis — nii ei leki avalikku reposse sinu pere nimed.

Kulud loetakse **kuude kaupa ja kuu on tervik**: oktoobri arved, mis
makstakse novembris, on novembri kulud. Perioodiaruanne katab täiskuud
alates alguskuust (nt november 2026 – oktoober 2027), mitte päevade
kaupa.

- **Ühine** — jagatakse leibkonnaliikmete arvuga
- **Otsene** — 100% eestkostetava oma (ravimid, riided, visiidid)
- **Välja** — ei lähe aruandesse (kinnisvara parendus, teiste kulud)

Kuuvaates „Eestkoste“ näitab ühiseid kulusid, ÷ N, otseseid kulusid ja
eestkostetava osa. Kui kuu alguses on kulusid, mis jäävad enne perioodi
algust (nt 10.11 arved, kui periood algab 11.11), näitab dialoog seda
eraldi: mitu kulu ja mis kategooriates need on. Need jäävad eelmisesse
aruandesse. „Märgi kulusid“ avab sahtli, kus iga kulurea juures on
nupp **ühine → otsene → välja**; see kirjutab kategooria vaikeväärtuse üle.
Sahtlis on ka **jagamise filter**, et ühiseid, otseseid ja välja jäetud
ridu eraldi üle vaadata.

Näiteid, mida nii lahendada:

- K-Rautast ostetud televiisor (kategooria „Kodu & remont“, vaikimisi
  välja) → märgi rea peal **ühine**.
- Üürikorteri kommunaalkulud → **välja** (kas kategooria vaikeväärtusena
  seadetes või rea peal).
- Eestkostetava telefoniarve, mis on makstud pereliikme kontolt →
  **otsene**.
- Elekter, internet ja TV → **ühine**; igaühe isiklik telefoniarve →
  **otsene**.

Käsitsi kande dialoogis („Lisa kanne“) saab jagamise kohe valida:
kategooria järgi, ühine, otsene või välja.

**Eestkostetava konto on isiklik.** Kõik tema kontolt tehtud kulud loetakse
otsesteks (ei lähe ühisesse) ja tema väljaminevad ülekanded on **tasutud
osa**, mitte kulu. Ülekanne loetakse selle kuu katteks, mida ta katab —
vaikimisi **eelmine kuu**, sest makse tehakse järgmise kuu alguses.
Perioodi algusest varasemad maksed (nt oktoobri eest) jäävad eelmisesse
aruandesse. Aruanne näitab kõrvuti arvestuslikku osa ja tegelikult tasutut:

```
Arvestuslik osa   610,81
Tasutud eestkostetavale 600,00
Vahe              −10,81
```

Nii on kohtule näha, kuidas osa arvutati ja kuidas see tegelikult tasuti.

Aasta vahekaart liidab eestkostetava profiili sissetulekud (pension,
toetused, pereliikme ülekanded) ja arvutab kuude keskmise kulu. Aruande
saab printida või PDF-iks salvestada.

**Ülekandeplaan.** Kuu aruandel on eraldi plokk, kus eestkostetava osa on
kategooriate kaupa lahti jagatud ja iga rea juures on pangale sobiv
selgitus („Eestkoste osa november 2026 · Toidukaubad“). Read liidetakse
täpselt kogusummaks (sendiümmardus korrigeeritakse suurimal real).
„Kopeeri summa“ paneb kogusumma lõikelauale.

Ülekandeplaan sisaldab ainult seda, mida **teised on tasunud**: ühine ÷ N
+ otsesed kulud teiste profiilidest. Eestkostetava enda kontolt juba
tasutud otsesed kulud on aruandel eraldi real „sh tema kontolt juba
tasutud“ ja ülekanne neid ei nõua.

**Pere panus.** Seadetes saab määrata hinnangulised väärtused selle kohta,
mida pere pakub tasuta:

- eluase (üüri ekvivalent, **ilma kommunaalideta**),
- söögivalmistamine (**töö**; toiduained on juba eestkostetava kuludes),
- pesu ja koristus,
- sõiduk (kulum, kindlustus, juhtimine; **kütus on juba kuludes**).

Aruanne näitab neid eraldi „pere panusena“ — need ei lähe eestkostetava
kuludesse ega ülekandeplaani. Kõrvuti on eestkostetava oma tulu ja
arvestatud kulud, nii et on näha, kui palju pere tegelikult katab. Read on
tahtlikult nii sõnastatud, et midagi ei loetaks kaks korda.

**Märkus kohtule.** Seadetes on vabatekst väli, mille sisu trükitakse iga
aruande lõppu. Sinna saab kirjutada korduvad selgitused — omand, pere
panus, renoveerimine — ilma et peaks iga kord uuesti seletama.

## Käsitsi kanded

Pangaväljavõttel ei ole sularaha. „Lisa kanne“ avab dialoogi, kuhu paned
kuupäeva, summa, tüübi (kulu/tulu), kategooria ja kirjelduse. Kanne
salvestub valitud kuu alla eraldi „käsitsi“ impordina, nii et ajalugu on aus
ja rida saab hiljem kustutada.

Dialoogis saab valida ka **profiili** — nii saab sularahaostu lisada otse
eestkostetava profiili (seal loetakse see automaatselt otseseks kuluks) ilma
profiili vahetamata. Väljale **„Tšekk / dokument“** kirjuta tšekinumber või
kuupäev; viide jääb kande juurde ja on sahtlis nähtav.

Kui tšekk on juba digitaalsel kujul, saab selle kande külge **failina
lisada**: ava sahtlis rida → „Lisa tšekk“. Lubatud on pildid (jpg, png,
webp, heic) ja PDF, kuni 10 MB. Fail avaneb uues vahekaardis ja seda saab
sealt ka eemaldada. Failid hoitakse andmekaustas `attachments/`.

Näiteks: jalatsid Magaziinist 24,99 € sularahas, kui kaardilimiit ei
lubanud — lisa kanne profiili Mari, kategooria „Rõivad & jalatsid“,
tšekiviide juurde.

Käsitsi kanded lähevad kuu tuludesse ja kuludesse, aga **mitte
pangasaldo arvutusse** — veeris näitab pangasaldo muutust ja selle all
eraldi „käsitsi“ summat.

## Eksport

„Ekspordi CSV“ allalaadib kuu tehingud:

```
Kuupäev;Saaja;Selgitus;Kategooria;Summa;Valuuta;Deebet/Kreedit
2026-11-30;Turg;värske kala;Toidukaubad;12,50;EUR;D
```

UTF-8 BOM, semikoolon eraldaja ja koma decimal — Excel ja LibreOffice
avavad selle Eesti seadetega ilma importimisvõlurita.

## Aruanne

„Aruanne“ avab kategooriavaliku: märgi need, mida väljavõttel näha tahad
(nt Toidukaubad ja Kütus). Iga kategooria kõrval on kuu summa, et valida
oleks lihtne.

Aruanne koosneb **kokkuvõttest** (kategooria, tehingute arv, summa,
tüübipõhised vahesummad) ja **kategooriate kaupa tehingutabelitest**.
„Prindi“ avab brauseri printimise, kust saab ka PDF-iks salvestada.

Aruanne on alati hele, ka tumedas teemas. Prindil on ainult paber: ülariba,
nupud ja rakenduse raamistik jäävad välja, tabeliread ei murdu lehe keskelt.

## Teema

Vaikimisi **tume**, ühe nupuga hele (päike/kuu ülaribas). Valik salvestub
brauserisse ja jääb kehtima.

## Profiilid

Igal profiilil on **oma andmebaas** — ühe profiili tehingud ei ole teisele
nähtavad. Profiile saab lisada ja kustutada „Seaded“ dialoogist.

Kui vana ühe failiga andmebaas (`kuluraamat.sqlite3`) on juba olemas,
teisaldatakse see automaatselt esimese profiili alla.

## Reeglite õppimine

Kui määrad tehingule kategooria, pakub teade „Jäta meelde“ nuppu. Avanevas
dialoogis saad mustri üle vaadata ja valida, kust seda otsida:

- **Saaja nimest** — vaikimisi, täpsem.
- **Selgitusest** — kui kaupmees on ainult selgituses.
- **Mõlemast** — laiem, tabab ka ümardusridu, kus selgituses on kaupmehe nimi.

Õpitud reeglid on seemnereeglitest ees. Käsitsi määratud kategooriaid ei
kirjutata kunagi üle. Reegleid saab „Seaded“ dialoogis kustutada.

## Mida parser teab

- **Pank tuvastatakse päise järgi.** Veerud kaardistatakse nime järgi, mitte
  positsiooni järgi — veergude järjekord võib muutuda. Päise-eelsed
  metaandmete read jäetakse vahele ja näidatakse hoiatusena.
- **Toetatud profiilid:** Swedbank (reatüübid 10/20/82/86), LHV, SEB ja
  üldine profiil. LHV/SEB failides ei ole saldokontrolli ridu; aruanne
  näitab siis „Kontrollandmeid ei ole”, mitte viga.
- **Impordi ajalugu** näitab, millise pangana fail tuvastati.
- **Kaks kuupäevavormingut korraga**: `1/11/2026` ja `13.11.2026`. Mõlemad
  on päev enne kuud.
- **Eesti summaformaat**: `1 655,11` → `1655.11`.
- **Reatüübid** (Swedbank): `10` algsaldo, `20` tehing, `82` käive
  (kontrollread), `86` lõppsaldo. Kontrollread ei lähe kuludesse.
- **Kodeering**: UTF-8 (BOM-iga või ilma), varuks cp1257.
- **Dedupe**: võti on `arhiveerimistunnus`. Sama faili teine import ei
  dubleeri; kattuvad kuud lisavad ainult uued read.
- **Kontroll iga kuvamise järel**: deebet ja kreedit vs faili käiberead,
  lõppsaldo vs alg − D + K. Kontroll arvutatakse andmebaasist uuesti.

Uue panga lisamine käib kahe faili kaudu: `kuluraamat/bank_profiles.py` ja
`crates/core/src/bank_profiles.rs`. Profiil kirjeldab veerunimed, kohustuslikud
väljad ja selle, kas failis on reatüübid. Testid on `tests/test_bank_profiles.py`
ja `crates/core/tests/bank_profiles.rs`.

## Neli liikumistüüpi

| Tüüp | Läheb tuludesse | Läheb kuludesse | Mõjutab saldot |
|---|---|---|---|
| Tulu | ✓ | – | ✓ |
| Kulu | – | ✓ | ✓ |
| Ülekanne (pereliige, oma konto) | – | – | ✓ |
| Säästmine (ümardus) | – | – | ✓ |

## Käsurea kasutus

```bash
.venv/bin/python -m kuluraamat import ~/Allalaadimised/statement.csv
.venv/bin/python -m kuluraamat import statement.csv --save --db ./test.sqlite3
```

## API

| Meetod | Tee | Mida teeb |
|---|---|---|
| GET | `/api/profiles` | profiilide nimekiri |
| POST | `/api/profiles` | uus profiil |
| DELETE | `/api/profiles/{slug}` | profiili ja selle andmete kustutamine |
| GET | `/api/months?profile=` | kuude nimekiri KPI-dega |
| GET | `/api/months/{YYYY-MM}?profile=` | kuu kokkuvõte, saldo, kontrollid |
| GET | `/api/transactions?month=&category=&q=` | tehingud sahtli jaoks |
| POST | `/api/transactions` | käsitsi kanne |
| PATCH | `/api/transactions/{id}` | kategooria muutmine |
| DELETE | `/api/transactions/{id}` | käsitsi kande kustutamine |
| GET | `/api/months/{YYYY-MM}/export.csv` | kuu CSV eksport |
| GET/POST | `/api/rules` | õpitud reeglid |
| DELETE | `/api/rules/{id}` | reegli kustutamine |
| GET | `/api/budgets` | kategooriate eelarved |
| PUT | `/api/budgets/{kategooria}` | eelarve määramine (0 = kustuta) |
| GET/PUT | `/api/settings` | leibkonna suurus, eestkostetav, periood, pereliikmete nimed |
| GET | `/api/guardianship/month?month=` | kuu jagatud kulud ja osa |
| GET | `/api/guardianship/period` | perioodi sissetulekud ja keskmised |
| PUT | `/api/transactions/{id}/share` | rea jagamistüüp |
| PUT | `/api/categories/{nimi}/share` | kategooria jagamistüüp |
| GET | `/api/categories` | kategooriate register |
| POST | `/api/categories` | uue kategooria loomine |
| PUT | `/api/categories/{nimi}` | ümbernimetamine |
| POST | `/api/categories/{nimi}/merge` | liitmine sihtkategooriaga |
| POST | `/api/import?profile=` | CSV üleslaadimine |

Dokumentatsioon jooksva serveri peal: `http://127.0.0.1:8765/api/docs`.

## Testid

```bash
.venv/bin/pip install -r requirements-dev.txt
.venv/bin/python -m pytest
node --check web/app.js

cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Pythoni testid (159) katavad API ja eestkoste loogika. Rusti testid (64)
katavad sama golden-väljavõtte, parseri, pangaprofiilid, SQLite impordi,
kuu kokkuvõtte, profiilid ja eestkoste arvutuse — numbrid peavad klappima
Pythoni omadega.

Testid kasutavad **anonüümitud** pangaväljavõtet
(`tests/fixtures/statement.csv`): konto, nimed, aadress ja viitenumbrid on
asendatud väljamõeldutega, aga struktuur ja äärijuhtumid on päris faili
omad — kaks kuupäevavormingut, ümardusread, käibe- ja saldokontroll,
kategoriseerimata read. Golden-numbrid on selle faili peal arvutatud.

Iga arendaja päris väljavõte käib `tests/fixtures/statement.private.csv`
faili, mis on `.gitignore`-s. Ära seda commiti ega jaga.

## Seis

- [x] **P0** — parser, kategoriseerimine, kuu kokkuvõte, golden-testid
- [x] **P1** — SQLite, dedupe, FastAPI
- [x] **P2** — veebivaade, lohistamisega import, kategooria muutmine
- [x] **P3** — reegli õppimine, profiilid, kategooria süvavaade, tehingud sahtlis
- [x] **P4a** — tume/hele teema, mitme kuu trend
- [x] **P4b** — eelarved kategooriate kaupa
- [x] **P4c** — käsitsi kanded ja CSV eksport
- [x] **P4d** — kategooriate loomine, ümbernimetamine ja liitmine
- [x] **P4e** — valitav prinditav aruanne
- [x] **P5** — ühised kategooriad, jagamistüübid, eestkoste kuu- ja perioodiaruanne
- [x] **F0** — avalik repo: AGPL-3.0, anonüümne testfail, CI
- [x] **F1** — Rust core + axum server (parser, SQLite, eestkoste, sama API/UI)
- [x] **F2a** — Tauri 2 kest (sama server ja UI töölauaaknas)
- [x] **F2b** — installerid: Linux (deb/rpm/AppImage) ja Windows/macOS CI kaudu
- [x] **F3** — GitHub Releases + automaatne build (v0.1.2 avaldatud)
- [ ] **F4** — Svelte 5 UI (valikuline)

## Privaatsus

Rakendus ei saada andmeid kuhugi. Kogu töö käib `127.0.0.1` peal ja andmed
on `~/.local/share/kuluraamat/` kaustas (Windowsis
`%APPDATA%\kuluraamat\`). Varundus = selle kausta kopeerimine.

Avalikus repos on ainult kood ja anonüümitud testandmed. Päris nimed,
IBAN-id, aadressid ja tšekid jäävad sinu masinasse.

## Kaastöö

Vea- ja ideearuanded on oodatud GitHubi issues. Enne suuremat muudatust
ava palun issue, et arutada lähenemine läbi. Saadetud panused litsentsitakse
samade tingimustega nagu projekt (AGPL-3.0).

## Litsents

GNU Affero General Public License v3.0 — vt [LICENSE](LICENSE).
