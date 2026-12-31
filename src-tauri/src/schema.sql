CREATE TABLE records (
  collection TEXT NOT NULL,
  id TEXT NOT NULL,
  project TEXT NOT NULL,
  chat TEXT NOT NULL,
  body TEXT NOT NULL CHECK(json_valid(body) AND json_extract(body,'$.id')=id),
  PRIMARY KEY(collection,id)
);
CREATE INDEX by_scope ON records(collection,project,chat);
CREATE TABLE events (
  seq INTEGER PRIMARY KEY AUTOINCREMENT,
  collection TEXT NOT NULL, id TEXT NOT NULL, run TEXT NOT NULL,
  event TEXT NOT NULL, status TEXT NOT NULL, at INTEGER NOT NULL
);
CREATE INDEX by_run ON events(run,seq);
CREATE TABLE requests (id TEXT PRIMARY KEY, fingerprint TEXT NOT NULL, receipt TEXT NOT NULL, at INTEGER NOT NULL);
CREATE TABLE leases (resource TEXT PRIMARY KEY, owner TEXT NOT NULL, token TEXT NOT NULL, issued INTEGER NOT NULL);
CREATE TABLE files (project TEXT NOT NULL, path TEXT NOT NULL, modified INTEGER NOT NULL, size INTEGER NOT NULL, symbols TEXT, PRIMARY KEY(project,path));
PRAGMA user_version=1;
