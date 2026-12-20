<!-- section: Fixed -->
- A Python change to an attribute of a returned object (`out.code = 30`) no longer reads `exposed` because a test reads the string key of the same name (`response["code"]`), and the reverse. A bytes key (`b"code"`) is now its own key too, so a test that reads `response[b"code"]` counts for a change to that key and a read of `response["code"]` does not (#18742).
