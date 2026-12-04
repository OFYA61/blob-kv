Improve the database engine storage from a single log file to multiple log files with hint files and compaction.

### Multiple log files

When a set size limit is reached, mark the previous log file as *constant* and create a new log file. Update the in memory index to keep track of in which file the *value* of a *key* is located at.

### Hint files

These will contain index information to speed-up startup and recovery. The engine won't have to read the entire log history to get the most up-to-date data.

### Manifest file

A file at the top level that contains information about the database and it's files.