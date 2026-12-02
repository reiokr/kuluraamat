# Testandmed

`statement.csv` on **anonüümitud** Swedbanki kuu väljavõte. Konto number, nimed,
aadress, kaarditunnus ja viitenumbrid on asendatud väljamõeldutega. Fail
säilitab päris väljavõtte struktuuri ja äärijuhtumid:

- kaks kuupäevavormingut (`1/11/2026` ja `13.11.2026`),
- säästmise ümardusread („Rahakogujasse“),
- pereliikme ülekanded mõlemas suunas,
- käibe- ja saldokontrolli read (10/82/86),
- kategoriseerimata ja mitme reegliga kaetud kaupmehed.

Golden-numbrid testides on arvutatud selle faili peal. Kui faili muudad,
pead uuendama `tests/test_statement.py`, `tests/test_db.py` ja
`tests/test_api.py` ootused.

## Päris väljavõte

Oma päris väljavõtet testida tahad? Pane see nimega
`statement.private.csv` siia kausta. See on `.gitignore`-s ega lähe
kunagi reposse. Ära lisa päris faili `statement.csv` nime alla.
