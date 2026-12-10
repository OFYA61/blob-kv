Log files will have a maximum allowed size. A sensible default would be 256Mb. Allow this value to be set via command line arguments and environment variables by the user. Also allows for writing tests with smaller log file sizes.
### Log file structure

The structure of the log file and the record shape are maintained. No changes here.
### Appending a new record to the log

1. Check if new record plus size of log exceeds maximum size, if not simply append the record and be done
2. Create a new log file
3. Lock the old log file
4. Insert record to new log file
5. Generate a hint file (see [[Hint files]]) for the old log file
### Log file naming convention

Prefer using numbers starting from 0 as the main name of the log with the `.log` file extension. Pad the name with 0s to the left so that each log file contains 6 digits in their name, e.g. `000000.log`, `000032.log`. Any new log files created must have get a digit which is greater than the greatest log file index.