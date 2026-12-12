A hint file will contain an index of keys with their offsets for a locked log file. This will allow the engine to read the hint file and populate it's in memory index without having to go through the entire log file, which might contain dead entries.
### Hint file record model

| Field         | Purpose                                                                                                                              | Size                                         |
| ------------- | ------------------------------------------------------------------------------------------------------------------------------------ | -------------------------------------------- |
| Record length | The size of the encoded record                                                                                                       | 4 bytes                                      |
| File offset   | Contains the offset location of the record in the log file                                                                           | 8 bytes                                      |
| Key length    | Number of key bytes                                                                                                                  | 4 byte                                       |
| Key bytes     | Stores the key in UTF-8                                                                                                              | Variable, max limit determined by the engine |
| Checksum      | Used to detect corruption (calculated using every field except the `Checksum` field itself). Use `CRC32C` as the checksum algorithm. | 4 bytes                                      |
### Generating a hint file

A hint file will be generated when a log file is marked as immutable.
1. Go through all the records in the log file
2. Build out the index as if the DB engine is starting up
3. Transform into the record model and write data to a file named after `NAME_OF_LOG_FILE.hint`