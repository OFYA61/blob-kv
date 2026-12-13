Improve the database engine storage from a single log file to multiple log files with hint files. This step will be a preface to log compaction and SSTable for keys later down the line to avoid storing the entire DB index in memory in case the DB gets large.

Standardize a data directory structure for the DB
### Multiple log files

When a set size limit is reached, mark the previous log file as *immutable* and create a new log file. Create a hint file which will contain an index of the saved log file. Update the in memory index to keep track of multiple log files.
### Hint files

These will contain an index of the immutable log files to speed up startup time.
### Whats out of scope?
* compaction
* SSTable for keys
* manifest file
* multiple levels of log files
### Implementation details
* [[Multiple log files]]
* [[Hint files]]
* [[DB Engine Modifications]]
* [[Data directory structure]]
* [[Improve Testing Harness]]