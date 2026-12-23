// The classic Users & Orders schema, in Tutorial D.

VAR Users REAL RELATION { user_id INTEGER, name CHAR, email CHAR } KEY { user_id };
VAR Orders REAL RELATION { order_id INTEGER, user_id INTEGER, total INTEGER } KEY { order_id };

// Foreign key, written as a plain relational constraint: there must be no
// user_id in Orders that is not in Users.
CONSTRAINT orders_user_fk IS_EMPTY ( Orders { user_id } MINUS Users { user_id } );

INSERT Users RELATION {
  TUPLE { user_id 1, name "Alice", email "alice@example.com" },
  TUPLE { user_id 2, name "Bob",   email "bob@example.com" },
  TUPLE { user_id 3, name "Carol", email "carol@example.com" }
};

INSERT Orders RELATION {
  TUPLE { order_id 100, user_id 1, total 2500 },
  TUPLE { order_id 101, user_id 1, total 1200 },
  TUPLE { order_id 102, user_id 2, total 800 }
};

// Who ordered what, for orders over 10.00?
Users JOIN Orders WHERE total > 1000 { name, order_id, total };

// Spend per user.
SUMMARIZE (Users JOIN Orders) BY { name } : { orders := COUNT(), spent := SUM(total) };

// Users who have never ordered.
(Users NOT MATCHING Orders) { name };

// ---- Operators -----------------------------------------------------------

// Built-in operators.
EXTEND Users : { shout := UPPER(name), email_length := LENGTH(email) } { shout, email_length };

// A user-defined operator. Calls are inlined, so the engine only ever sees
// built-ins and can optimise straight through them.
OPERATOR WITH_TAX (CENTS INTEGER) RETURNS INTEGER;
  RETURN CENTS + CENTS / 10;
END OPERATOR;

EXTEND Orders : { with_tax := WITH_TAX(total) } { order_id, total, with_tax };

// Relation literals hold expressions, not just values.
RELATION { TUPLE { answer 6 * 7, greeting UPPER("hello"), taxed WITH_TAX(100) } };

// ---- Types ---------------------------------------------------------------

// A user-defined type with one possible representation (possrep) and a
// constraint. The type's name is its selector, and every selector call
// checks the constraint.
TYPE ADDRESS POSSREP { STREET CHAR, POSTCODE CHAR CONSTRAINT LENGTH(POSTCODE) = 4 };

VAR Addresses REAL RELATION { user_id INTEGER, address ADDRESS } KEY { user_id };

INSERT Addresses RELATION {
  TUPLE { user_id 1, address ADDRESS("1 Main St", "2000") },
  TUPLE { user_id 3, address ADDRESS("9 High St", "3000") }
};

// This one would fail the type's constraint, and insert nothing. Try it in
// the shell:
//   INSERT Addresses RELATION { TUPLE { user_id 3, address ADDRESS("4 Elm St", "123") } };

// THE_ operators read a value's components.
EXTEND (Users JOIN Addresses) : { postcode := THE_POSTCODE(address) } { name, postcode };

// Whole values compare for equality.
(Users JOIN Addresses WHERE address = ADDRESS("9 High St", "3000")) { name };

// User-defined operators work over user-defined types too.
OPERATOR ONE_LINE (A ADDRESS) RETURNS CHAR;
  RETURN THE_STREET(A) || ", " || THE_POSTCODE(A);
END OPERATOR;

EXTEND (Users JOIN Addresses) : { line := ONE_LINE(address) } { name, line };

// ---- Views ---------------------------------------------------------------

// A view (virtual relvar) is a named relational expression. It is queried
// like any relvar, and always reflects the data it is defined over.
VAR BigOrders VIRTUAL (Orders WHERE total > 1000);

VAR BigSpenders VIRTUAL ((BigOrders JOIN Users) { name });

BigSpenders;

// ---- Query plans ---------------------------------------------------------

// EXPLAIN shows how a query would be evaluated, without running it: the
// plan as built from the expression, the same plan after the optimizer,
// and the physical plan. (The plans are the execution engine's own, shown
// as a debugging aid.)
//
// Here the view is expanded in place: its filter ends up directly on the
// scan of Orders, and the join followed by a projection onto Users'
// attributes becomes a semi join.
EXPLAIN BigSpenders;

// Consecutive restrictions are merged into one filter.
EXPLAIN Orders WHERE total > 100 WHERE user_id = 1;

// EXPLAIN ANALYZE runs the query too, discarding its rows, and shows what
// each step did: rows produced, time taken, and how selective each filter
// was. The restriction, written after the join, is applied to Orders
// before it.
EXPLAIN ANALYZE (Users JOIN Orders) WHERE total > 1000;
