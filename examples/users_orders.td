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
