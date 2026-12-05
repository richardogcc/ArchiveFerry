PRAGMA user_version=2;
CREATE TABLE job(destination TEXT NOT NULL, identity TEXT NOT NULL, account TEXT NOT NULL, ready INTEGER NOT NULL DEFAULT 0, engine TEXT NOT NULL);
CREATE TABLE parts(id INTEGER PRIMARY KEY, path TEXT UNIQUE NOT NULL);
CREATE TABLE entries(
 id INTEGER PRIMARY KEY, part INTEGER NOT NULL REFERENCES parts, path TEXT NOT NULL,
 ordinal INTEGER NOT NULL, kind TEXT NOT NULL, size INTEGER NOT NULL, sha TEXT NOT NULL,
 blake TEXT NOT NULL, output TEXT, state TEXT NOT NULL, target TEXT, title TEXT,
 captured INTEGER, relation TEXT, media_id INTEGER REFERENCES entries, error TEXT,
 UNIQUE(part,path,ordinal)
);
CREATE INDEX output_index ON entries(output);
CREATE INDEX path_index ON entries(path,kind);
CREATE INDEX hash_index ON entries(sha,size);
CREATE INDEX target_index ON entries(target,kind);
CREATE INDEX media_index ON entries(media_id);
CREATE TABLE partial_copies(output TEXT PRIMARY KEY, sha TEXT NOT NULL, identity TEXT NOT NULL);
CREATE TABLE events(time TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP, operation TEXT NOT NULL, detail TEXT NOT NULL);
