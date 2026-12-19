import sys

# Command protocol v1: read {"action":"run","args":[...]} from stdin.
sys.stdin.read()
print('{"ok":true,"message":"demo command"}')
