@check_issue_4268
Feature: Check that issue 4268 does not reappear

	Scenario: Attributes from one view are not left behind in another
		Given I load the path /4268/views
		When I wait 500ms
		And I click the button toggle
		And I click the button read
		Then I see the result is the string title
		When I click the button toggle
		And I click the button read
		Then I see the result is the string class

	Scenario: Switching between attributes with Either swaps them
		Given I load the path /4268/either
		When I wait 500ms
		And I click the button toggle
		And I click the button read
		Then I see the result is the string data-a
		When I click the button toggle
		And I click the button read
		Then I see the result is the string class

	Scenario: Custom attributes with different names are not left behind
		Given I load the path /4268/custom
		When I wait 500ms
		And I click the button toggle
		And I click the button read
		Then I see the result is the string data-b data-c
		When I click the button toggle
		And I click the button read
		Then I see the result is the string data-a data-b
