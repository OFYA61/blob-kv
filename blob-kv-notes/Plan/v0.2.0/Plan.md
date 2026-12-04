**Goal**: replace the single log file with multiple log files with a set maximum size. Update the in memory cache to work with multiple log files. Introduce hint files and compaction after the fact.
### Multiple log files

* Set the default maximum size to 1kb (keep the default small for testing) and make it configurable
* When inserting an entry, if the size of the log file is going to exceed the maximum allowed size after the insertion, create a new log file
### In memory cache

* open and keep track of all the files in a list
* for each key, keep track of the open file index
* store the size of the value in memory for faster reads
### Database recovery

1. Discover database files
2. Identify active file
3. Sort files by their names/IDs
4. Read records in chronological order
5. Build the in memory cache
### Compaction

With time, we'll have a lot of stale entries which are no longer relevant, e.g.:
* entries who had multiple `SET` operations
* entries who had a lot of `SET` operations but ended up as `DEL` after a while
Compaction steps:
1. Select immutable data files
2. Read their records
3. Identify the latest live version of each key
4. Write those records into new data files respecting the maximum file size
5. Update database metadata file
6. Ensure rollback to old files is possible in case compaction fails
### Hint files

These are optimization for startup. Instead of reading every complete record and parsing every value during recovery of an immutable data file, load pre-computed index information.

Hint record format:
* key
* file ID
* record offset
* record size
* version
* checksum

#### When to build hint files?

When data file becomes immutable or when compaction happens. The hint files must provide a way to reconstruct the existing data files indexes without having to go through every record out there.

### Manifest file

Will contain general information about the database.
- list of data files with information on each
- list of hint files with information on each
- etc. (think of more stuff as implementing)
### Testing

- [ ] Restart recovery
- [ ] Crash during append
- [ ] Corrupt record
- [ ] Multiple updates
- [ ] Delete and restart
- [ ] Log rotation
- [ ] Compaction
- [ ] Recovery after compaction
- [ ] Hint recovery
- [ ] Large dataset