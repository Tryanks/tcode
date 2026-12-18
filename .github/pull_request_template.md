<!-- Apply the Review criteria in CONTRIBUTING.md. Keep only relevant details. -->

Describe the problem and resulting behaviour.

Explain ownership or abstraction changes, and which contract each changed test
protects. For removed coverage, identify the duplicate or retired contract.

List checks actually run and any validation gaps.

- [ ] This change alters the wire protocol: it only adds to the wire, a
      literal-message test shows an older version's lines still read, and if
      it is the first such change since the last release it adds one to
      `PROTOCOL_VERSION` (CONTRIBUTING.md, principle 9).
